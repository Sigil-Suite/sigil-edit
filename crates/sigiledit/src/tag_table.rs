// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tag table in the tag panel (requirements 3.1 to 3.5): the file
//! selected in the patient tree, its rows listed by
//! [`sigiledit_model::tags`] in one model the window's virtualized list
//! draws, and which sequences and items the user has opened, per file.
//!
//! While the *Search tags* field holds text (3.3), only the rows that match
//! and the sequences and items above them are listed, open. The filter is a
//! view: what the user has opened is kept as it was, and shows again when
//! the field is cleared. It stays while other files are shown.
//!
//! A click on a row selects it, and one row at a time can have its tag info
//! card (3.8) open: the card is listed as an entry of its own right after
//! the row, so the virtualized list draws it directly under the row. A
//! filter that hides the selected row hides its card, which shows again
//! when the row does. A click on a row below an open card leaves that card
//! on screen for the double-click interval, so the rows do not move under
//! the second click of a double-click.
//!
//! The model is changed in place, entry by entry, except for another file
//! or filter: a row on screen keeps its instance while a card or an editor
//! opens or closes, as the window counts the clicks of a double-click only
//! on one instance.
//!
//! A row whose element has a pending edit (4.3) carries the value as on
//! disk, so it reads *old → new* on the warning background; a value written
//! against a warning (8.4) is marked so, to be drawn in red. An element a
//! pending command deleted (4.1) is listed where it was, reading *old →
//! (deleted)*; such a row cannot be selected, and the *Search tags* filter
//! lists none.
//!
//! The selected row's value can be edited in place (4.1, 8.4): its Value
//! cell becomes a field, and a [`ValueEditor`] entry is listed right after
//! the row, as the card is, with the hint or the reason the value cannot be
//! stored. Only one of the card and the editor shows. Selecting another
//! row, showing another file or changing the filter ends the edit. Each
//! keystroke updates the two entries in place, so the field keeps its focus.
//! A value the file's character set cannot hold (8.5) offers *Switch file
//! to UTF-8 (ISO_IR 192)…* in its editor entry; once the file is switched,
//! [`TagTableState::inserted`] and [`TagTableState::retarget_editor`] keep
//! the edit open on the same element.
//!
//! An element added at any depth (4.7) moves the rows after it in its data
//! set: [`TagTableState::inserted`] keeps what is open, the selection and the
//! edit on the same elements. An item added, removed or moved (4.2) moves
//! the items after it: [`TagTableState::item_changed`] keeps them on the
//! same items.
//!
//! The compliance checks' results (13.0, 13.2), when they are of the
//! workspace as it is now, give each row whose element breaks a rule its
//! warning, and list each required attribute the file lacks where it would
//! be, reading *(missing)*. A closed sequence or item, the filter's
//! included, carries the number of warnings below it, at any depth, for its
//! marker, *3 warnings inside*; it has none while open, as they are then
//! listed. A row reading *(missing)* can be selected and has an info card,
//! but no editor. Results of an older revision are not drawn, as their
//! paths may no longer match the file. The card lists, beside the rules its
//! element breaks, the Fix of each warning whose fix is clear, and "Fix all
//! of this kind" where more than one open file raises it ([`CardFix`]).
//!
//! The model is set on the window once and refilled in place. Nothing here
//! changes a file: the session applies what the editor stages.

use std::collections::HashMap;
use std::rc::Rc;

use slint::{Model, ModelRc, VecModel};

use sigiledit_model::tags::path::{ItemShift, item_shifted, shifted};
use sigiledit_model::tags::{
    self, Definitions, NodePath, Part, RowIssue, TagCard, TagExpansion, TagFilter, TagRow,
    TagRowKind, ValueKind,
};
use sigiledit_model::{
    FileId, Finding, Fix, FixAllPlan, OpenFile, Place, Results, Workspace, fix_all_plan, fix_for,
};

use crate::ui::{TagRowKind as UiRowKind, TagTableRow, TagValueKind};
use crate::value_editor::{EnterOutcome, ValueEditor};

/// What one entry of the list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    /// The row of this node.
    Row(NodePath),
    /// A deleted element's row, which addresses nothing.
    Deleted,
    /// The row of a required attribute the file lacks, at this path, which
    /// addresses nothing in the file.
    Missing(NodePath),
    /// The info card of the selected row, just above it.
    Card,
    /// The hint or reason, and buttons, of the value being edited, just
    /// above it.
    Editor,
}

/// Where the field of the value being edited is drawn: see
/// [`TagTableState::editing_row`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditingRow {
    /// The edited row's model index.
    pub index: usize,
    /// The field's accessible name: `Value of (gggg,eeee) <name>`.
    pub label: String,
}

/// The Fix of one warning on the info card on screen (13.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardFix {
    /// The warning's entry on the card's *Compliance* line.
    pub entry: usize,
    /// The file.
    pub file: FileId,
    /// The warning.
    pub finding: Finding,
    /// Its fix.
    pub fix: Fix,
    /// "Fix all of this kind", when more than one open file raises it.
    pub all: Option<FixAllPlan>,
}

/// The file shown, its rows on screen and what is open in each file.
pub struct TagTableState {
    /// What is open, per file, kept while the workspace lives.
    expansions: HashMap<FileId, TagExpansion>,
    shown: Option<FileId>,
    /// What each entry on screen shows, by model index.
    entries: Vec<Entry>,
    /// The selected row of the file shown.
    selected: Option<NodePath>,
    /// Whether the selected row's info card is open.
    card_open: bool,
    /// A row whose card stays on screen though another row was clicked
    /// below it: until the double-click interval has passed, so a second
    /// click lands on the row the first one did (see [`Self::click`]).
    /// While set, its card is listed in place of the selected row's.
    closing: Option<NodePath>,
    /// The card on screen: the selected row's, while it is open and the row
    /// is listed.
    card: Option<TagCard>,
    /// The fixes of the card's warnings, those that have one.
    card_fixes: Vec<CardFix>,
    /// The *Search tags* filter, when the field holds text.
    filter: Option<TagFilter>,
    /// The field's text, trimmed.
    filter_text: String,
    /// The value being edited, in the file shown.
    editing: Option<ValueEditor>,
    /// The depth of the deepest row listed that has a tag.
    deepest: usize,
    /// The latest compliance results; drawn only while they are of the
    /// workspace's revision.
    results: Option<Rc<Results>>,
    /// Whether the next refresh lists the rows afresh, as for another file
    /// or another filter, rather than changing only what differs.
    relist: bool,
    model: Rc<VecModel<TagTableRow>>,
}

impl Default for TagTableState {
    fn default() -> Self {
        TagTableState {
            expansions: HashMap::new(),
            shown: None,
            entries: Vec::new(),
            selected: None,
            card_open: false,
            closing: None,
            card: None,
            card_fixes: Vec::new(),
            filter: None,
            filter_text: String::new(),
            editing: None,
            deepest: 0,
            results: None,
            relist: false,
            model: Rc::new(VecModel::default()),
        }
    }
}

impl TagTableState {
    /// Nothing shown.
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows on screen, for the window. The same model for the life of
    /// the state.
    pub fn model(&self) -> ModelRc<TagTableRow> {
        ModelRc::from(self.model.clone())
    }

    /// The file shown.
    pub fn shown(&self) -> Option<FileId> {
        self.shown
    }

    /// Shows `file` of `workspace`, or nothing. Returns whether another file
    /// is now shown, so the caller can scroll back to the top.
    pub fn show(&mut self, workspace: &Workspace, file: Option<FileId>) -> bool {
        let file = file.filter(|id| workspace.get(*id).is_some());
        let changed = file != self.shown;
        self.shown = file;
        if changed {
            self.selected = None;
            self.card_open = false;
            self.closing = None;
            self.editing = None;
            self.relist = true;
        }
        self.refresh(workspace);
        changed
    }

    /// The *Search tags* field now holds `text`: lists only the rows that
    /// match it, or every row again when it is blank. Returns whether the
    /// filter changed, so the caller can scroll back to the top.
    pub fn set_filter(&mut self, workspace: &Workspace, text: &str) -> bool {
        let filter = TagFilter::new(text);
        self.filter_text = text.trim().to_owned();
        if filter == self.filter {
            return false;
        }
        self.filter = filter;
        self.editing = None;
        self.closing = None;
        self.relist = true;
        self.refresh(workspace);
        true
    }

    /// The *Search tags* field's text, trimmed; empty when there is no
    /// filter.
    pub fn filter_text(&self) -> &str {
        &self.filter_text
    }

    /// Whether a file is shown, filtered, and no row matches: the tag panel
    /// says so in place of an empty table.
    pub fn no_matches(&self) -> bool {
        self.shown.is_some() && self.filter.is_some() && self.entries.is_empty()
    }

    /// The path of the row at model index `index`; `None` for the card, the
    /// editor and a deleted element's row.
    fn path_at(&self, index: usize) -> Option<NodePath> {
        match self.entries.get(index)? {
            Entry::Row(path) | Entry::Missing(path) => Some(path.clone()),
            Entry::Deleted | Entry::Card | Entry::Editor => None,
        }
    }

    /// Takes the latest compliance `results`, and lists the rows again.
    pub fn set_results(&mut self, workspace: &Workspace, results: Option<Rc<Results>>) {
        self.results = results;
        self.refresh(workspace);
    }

    /// The compliance results that are of `workspace` as it is now.
    fn current_results(&self, workspace: &Workspace) -> Option<Rc<Results>> {
        self.results
            .clone()
            .filter(|results| results.revision() == workspace.revision())
    }

    /// A click on row `index`. Another row is selected, and its info card
    /// opens if `auto_open` (*Auto-open info*); a click on the selected row
    /// closes its card, or opens it again. An item has no card: a click
    /// selects it and closes any card.
    ///
    /// A click on another row below an open card selects it at once, but
    /// leaves that card on screen, and opens none, until
    /// [`Self::settle_card`] or the next thing done in the table: closing
    /// it now would move the clicked row up by the card's height, and the
    /// second click of a double-click would land on another row (Bug 709).
    /// The caller settles the card once the double-click interval has
    /// passed, while [`Self::card_closing`] says one stays.
    pub fn click(&mut self, workspace: &Workspace, index: usize, auto_open: bool) {
        let Some(path) = self.path_at(index) else {
            return;
        };
        if let Some(editor) = &self.editing {
            if *editor.node() == path {
                return;
            }
            self.editing = None;
        }
        let card_above = self
            .entries
            .iter()
            .position(|entry| *entry == Entry::Card)
            .is_some_and(|card| card < index);
        // The row whose card is on screen: one left there by an earlier
        // click, or the selected row's.
        let on_screen = self.closing.take().or_else(|| self.selected.clone());
        if self.selected.as_ref() == Some(&path) {
            self.card_open = !self.card_open && !path.is_item();
        } else {
            self.card_open = auto_open && !path.is_item();
            if card_above {
                self.closing = on_screen;
            }
            self.selected = Some(path);
        }
        self.refresh(workspace);
    }

    /// Whether a card stays on screen after a click on a row below it,
    /// until [`Self::settle_card`].
    pub fn card_closing(&self) -> bool {
        self.closing.is_some()
    }

    /// The double-click interval has passed since a click on a row below
    /// an open card: closes that card, and opens the selected row's if
    /// the click opened it. Returns whether anything changed.
    pub fn settle_card(&mut self, workspace: &Workspace) -> bool {
        if self.closing.take().is_none() {
            return false;
        }
        self.refresh(workspace);
        true
    }

    /// A double-click on row `index`: selects it and opens its info card,
    /// with *Auto-open info* on or off.
    pub fn open_card(&mut self, workspace: &Workspace, index: usize) {
        let Some(path) = self.path_at(index) else {
            return;
        };
        if self.editing.as_ref().is_some_and(|e| *e.node() == path) {
            return;
        }
        self.editing = None;
        self.closing = None;
        self.card_open = !path.is_item();
        self.selected = Some(path);
        self.refresh(workspace);
    }

    /// Selects row `index`, with no card, as a right-click or a
    /// double-click on its Value cell does before acting on it. Returns
    /// whether it is a row that can be selected.
    pub fn select(&mut self, workspace: &Workspace, index: usize) -> bool {
        let Some(path) = self.path_at(index) else {
            return false;
        };
        let settled = self.closing.take().is_some();
        if self.selected.as_ref() != Some(&path) {
            self.editing = None;
            self.card_open = false;
            self.selected = Some(path);
            self.refresh(workspace);
        } else if settled {
            self.refresh(workspace);
        }
        true
    }

    /// Selects nothing, and ends any edit: after the selected element is
    /// deleted.
    pub fn clear_selection(&mut self, workspace: &Workspace) {
        self.selected = None;
        self.card_open = false;
        self.closing = None;
        self.editing = None;
        self.refresh(workspace);
    }

    /// Edit › Edit Value, Enter, or a double-click on the Value cell:
    /// starts editing the selected row's value in place, closing its card.
    /// Returns whether an edit started: not when nothing is selected, or the
    /// selected element's value cannot be edited in place.
    pub fn start_edit(&mut self, workspace: &Workspace) -> bool {
        let (Some(id), Some(node)) = (self.shown, self.selected.clone()) else {
            return false;
        };
        if self.editing.as_ref().is_some_and(|e| *e.node() == node) {
            return true;
        }
        let Ok(target) = workspace.edit_target(id, &node) else {
            return false;
        };
        self.editing = Some(ValueEditor::start(target, node));
        self.card_open = false;
        self.closing = None;
        self.refresh(workspace);
        true
    }

    /// Why the value of row `index` cannot be edited in place, as the status
    /// bar says after a double-click on its Value cell: `None` when it can
    /// be, or when the entry is no row to act on (the card, the editor, a
    /// deleted element's row).
    pub fn why_not_editable(&self, workspace: &Workspace, index: usize) -> Option<String> {
        let id = self.shown?;
        let entry = self.entries.get(index)?;
        let row = self.model.row_data(index)?;
        let what = if row.kind == UiRowKind::Item {
            row.item_label.to_string()
        } else {
            format!("{} {}", row.tag, row.name)
        };
        let reason = match entry {
            Entry::Missing(_) => "The file lacks it: add it first".to_owned(),
            Entry::Row(path) => workspace.edit_target(id, path).err()?.to_string(),
            Entry::Deleted | Entry::Card | Entry::Editor => return None,
        };
        Some(format!("{what} cannot be edited in place. {reason}."))
    }

    /// The value being edited, if any.
    pub fn editing(&self) -> Option<&ValueEditor> {
        self.editing.as_ref()
    }

    /// Where the table draws the field of the value being edited: the
    /// edited row's model index and the field's accessible name. `None`
    /// when nothing is being edited.
    pub fn editing_row(&self) -> Option<EditingRow> {
        let editor = self.editing.as_ref()?;
        let index = self
            .entries
            .iter()
            .position(|entry| *entry == Entry::Row(editor.node().clone()))?;
        let row = self.model.row_data(index)?;
        Some(EditingRow {
            index,
            label: format!("Value of {} {}", row.tag, row.name),
        })
    }

    /// The field now holds `text`: checks it again, and updates the
    /// edited row and its editor entry in place.
    pub fn edited(&mut self, text: &str) {
        let Some(editor) = &mut self.editing else {
            return;
        };
        editor.edited(text.to_owned());
        self.update_editor_entries();
    }

    /// Enter in the field: what the editor says to do. An unchanged value
    /// ends the edit; a blocked one stays.
    pub fn enter(&mut self, workspace: &Workspace) -> Option<EnterOutcome> {
        let outcome = self.editing.as_ref()?.enter();
        match &outcome {
            EnterOutcome::Unchanged => self.cancel_edit(workspace),
            EnterOutcome::Blocked => self.update_editor_entries(),
            EnterOutcome::Stage(_) => {}
        }
        Some(outcome)
    }

    /// Esc in the field, or *Cancel*: ends the edit, leaving the element
    /// unchanged.
    pub fn cancel_edit(&mut self, workspace: &Workspace) {
        if self.editing.take().is_some() {
            self.refresh(workspace);
        }
    }

    /// Ends the edit and gives the editor back, so the session can apply
    /// what it staged; nothing is listed again until the session refreshes.
    pub fn take_editor(&mut self) -> Option<ValueEditor> {
        self.editing.take()
    }

    /// Puts back an editor taken with [`Self::take_editor`] whose value
    /// was not staged, as it was, and lists it again.
    pub fn resume_editor(&mut self, workspace: &Workspace, editor: ValueEditor) {
        self.editing = Some(editor);
        self.refresh(workspace);
    }

    /// Puts back an editor whose staged value the file refused, for
    /// `reason`, and lists it again.
    pub fn restore_editor(
        &mut self,
        workspace: &Workspace,
        mut editor: ValueEditor,
        reason: String,
    ) {
        editor.refuse(reason);
        self.editing = Some(editor);
        self.refresh(workspace);
    }

    /// A fix added the attribute `tag` that `file` lacked at `index` of the
    /// data set of the item `item` (the top level when `None`), after
    /// [`Self::inserted`] moved the rows on: a selection on its *(missing)*
    /// row moves to the element added, and its card stays open.
    pub fn missing_added(&mut self, file: FileId, item: Option<&NodePath>, tag: u32, index: usize) {
        if self.shown != Some(file) {
            return;
        }
        let levels = item.map_or(&[][..], |item| item.levels.as_slice());
        let Some(selected) = &self.selected else {
            return;
        };
        let on_missing_row = selected.part == Part::Body
            && selected.levels.len() == levels.len() + 1
            && selected.levels[..levels.len()] == *levels
            && selected.levels.last().is_some_and(|level| {
                level.tag == tag && level.element >= tags::rows::MISSING_INDEX
            });
        if !on_missing_row {
            return;
        }
        self.selected = match item {
            Some(item) => item.element_at(index, tag),
            None => Some(NodePath::top(Part::Body, index, tag)),
        };
    }

    /// An element was added at `index` of a data set of `part` of `file`:
    /// of the item at `item`, or of the top level when `item` is `None`, as
    /// switching to UTF-8 adds (0008,0005) or *Add element* adds one. What is
    /// open, the selection and the edit at or after it in that data set move
    /// one place on, so they stay on the same elements.
    pub fn inserted(&mut self, file: FileId, part: Part, item: Option<&NodePath>, index: usize) {
        let levels = item.map_or(&[][..], |item| item.levels.as_slice());
        if let Some(expansion) = self.expansions.get_mut(&file) {
            expansion.shift_at(part, levels, index);
        }
        if self.shown != Some(file) {
            return;
        }
        self.closing = None;
        if let Some(selected) = self.selected.take() {
            self.selected = Some(shifted(selected, part, levels, index));
        }
        if let Some(editor) = &mut self.editing {
            let node = shifted(editor.node().clone(), part, levels, index);
            let target = editor.target().clone();
            editor.retarget(target, node);
        }
    }

    /// The items of the sequence at `sequence` of `file` changed by `shift`:
    /// an item was added, removed or moved. What is open, the selection and
    /// the edit in an item follow it to its new place; in a removed item,
    /// the selection moves to the sequence's row, and the edit ends.
    pub fn item_changed(&mut self, file: FileId, sequence: &NodePath, shift: ItemShift) {
        if let Some(expansion) = self.expansions.get_mut(&file) {
            expansion.shift_items(sequence, shift);
        }
        if self.shown != Some(file) {
            return;
        }
        self.closing = None;
        if let Some(selected) = self.selected.take() {
            self.selected =
                Some(item_shifted(selected, sequence, shift).unwrap_or(sequence.clone()));
        }
        if let Some(editor) = &mut self.editing {
            match item_shifted(editor.node().clone(), sequence, shift) {
                Some(node) => {
                    let target = editor.target().clone();
                    editor.retarget(target, node);
                }
                None => self.editing = None,
            }
        }
    }

    /// Points the edit at its element as the workspace has it now, keeping
    /// the text typed: after the file was switched to UTF-8, the same text
    /// is checked in the new character set. An element that can no longer
    /// be edited ends the edit.
    pub fn retarget_editor(&mut self, workspace: &Workspace) {
        let Some(editor) = &mut self.editing else {
            return;
        };
        let node = editor.node().clone();
        match self.shown.map(|id| workspace.edit_target(id, &node)) {
            Some(Ok(target)) => editor.retarget(target, node),
            _ => self.editing = None,
        }
        self.refresh(workspace);
    }

    /// Updates the edited row and the editor entry from the editor, in
    /// place: the field on screen keeps its focus and its text.
    fn update_editor_entries(&self) {
        let Some(editor) = &self.editing else {
            return;
        };
        let row = self
            .entries
            .iter()
            .position(|entry| *entry == Entry::Row(editor.node().clone()));
        if let Some(row) = row
            && let Some(mut data) = self.model.row_data(row)
        {
            data.edit_text = editor.text().into();
            data.blocked = editor.is_blocked();
            data.warning = editor.warning().is_some();
            self.model.set_row_data(row, data);
        }
        if let Some(at) = self
            .entries
            .iter()
            .position(|entry| *entry == Entry::Editor)
            && let Some(data) = self.model.row_data(at)
        {
            self.model
                .set_row_data(at, editor_row(at, data.depth as usize, editor));
        }
    }

    /// Shows the element at `path` of the file shown, as when a match of
    /// Find in all files is revealed, or the row of a required attribute
    /// the file lacks there, as the Compliance view's *Go to tag* does:
    /// opens the sequences and items above it, selects its row with no info
    /// card, and returns the row's index, or `None` when no file is shown or
    /// the row is not listed (the *Search tags* filter hides it).
    pub fn reveal(&mut self, workspace: &Workspace, path: &NodePath) -> Option<usize> {
        let id = self.shown?;
        let expansion = self.expansions.entry(id).or_default();
        let mut parent = path.parent();
        while let Some(above) = parent {
            if !expansion.is_open(&above) {
                expansion.toggle(&above);
            }
            parent = above.parent();
        }
        self.selected = Some(path.clone());
        self.card_open = false;
        self.closing = None;
        self.refresh(workspace);
        self.entries.iter().position(|entry| match entry {
            Entry::Row(row) | Entry::Missing(row) => row == path,
            _ => false,
        })
    }

    /// The info card on screen, if one is open and its row is listed.
    pub fn card(&self) -> Option<&TagCard> {
        self.card.as_ref()
    }

    /// The fixes the info card on screen offers, one per warning that has
    /// one, in the order of its *Compliance* line.
    pub fn card_fixes(&self) -> &[CardFix] {
        &self.card_fixes
    }

    /// The selected row of the file shown.
    pub fn selected(&self) -> Option<&NodePath> {
        self.selected.as_ref()
    }

    /// The depth of the deepest element or sequence row listed, deleted
    /// ones included, or 0 when none is: the table's columns leave room for
    /// its tag. Item rows have no tag, so they do not count.
    pub fn deepest(&self) -> usize {
        self.deepest
    }

    /// A click on the caret of row `index`: opens or closes that one
    /// sequence or item. Does nothing while filtered: the filter shows what
    /// lies above its matches open, and what the user opened is kept for
    /// when the field is cleared.
    pub fn toggle(&mut self, workspace: &Workspace, index: usize) {
        if self.filter.is_some() {
            return;
        }
        let (Some(id), Some(path)) = (self.shown, self.path_at(index)) else {
            return;
        };
        self.expansions.entry(id).or_default().toggle(&path);
        self.closing = None;
        self.refresh(workspace);
    }

    /// View › Expand All Sequences: opens every sequence and item of the
    /// file shown. While filtered, the rows on screen stay as the filter
    /// lists them, and the change shows when the field is cleared.
    pub fn expand_all(&mut self, workspace: &Workspace) {
        let Some(open) = self.shown.and_then(|id| workspace.get(id)) else {
            return;
        };
        self.expansions
            .entry(open.id)
            .or_default()
            .expand_all(&open.file);
        self.closing = None;
        self.refresh(workspace);
    }

    /// View › Collapse All Sequences: only the top-level elements of the
    /// file shown. While filtered, as for [`Self::expand_all`].
    pub fn collapse_all(&mut self, workspace: &Workspace) {
        let Some(id) = self.shown else {
            return;
        };
        self.expansions.entry(id).or_default().collapse_all();
        self.closing = None;
        self.refresh(workspace);
    }

    /// Lists the rows on screen again, and the info card under the
    /// selected row: after a private dictionary loaded, anything selected,
    /// opened or closed, or the filter changed.
    pub fn refresh(&mut self, workspace: &Workspace) {
        self.card = None;
        self.card_fixes.clear();
        self.deepest = 0;
        let Some(open) = self.shown.and_then(|id| workspace.get(id)) else {
            self.entries.clear();
            self.relist = false;
            self.model.set_vec(Vec::new());
            return;
        };
        let dictionaries = workspace.private_dictionaries();
        let mut rows = match &self.filter {
            Some(filter) => tags::filtered_rows(&open.file, dictionaries, filter),
            None => {
                let expansion = self.expansions.entry(open.id).or_default();
                tags::rows(&open.file, expansion, dictionaries)
            }
        };
        tags::mark_pending(&mut rows, open.id, workspace);
        let results = self.current_results(workspace);
        if self.filter.is_none() {
            tags::mark_deleted(&mut rows, open.id, workspace);
            if let Some(results) = &results {
                tags::mark_issues(&mut rows, open.id, results);
            }
        } else if let Some(results) = &results {
            // The filter lists no missing rows, but its rows keep their
            // warnings, and a closed sequence the count of those below it.
            for row in rows.iter_mut().filter(|row| row.kind != TagRowKind::Item) {
                row.issue = RowIssue::of(&results.findings_at(open.id, &row.path));
            }
            tags::mark_inside(&mut rows, open.id, results);
        }
        // An edit whose row is no longer listed ends.
        if let Some(editor) = &self.editing
            && !rows
                .iter()
                .any(|row| !row.deleted && row.path == *editor.node())
        {
            self.editing = None;
        }
        self.deepest = rows
            .iter()
            .filter(|row| row.kind != TagRowKind::Item)
            .map(|row| row.depth)
            .max()
            .unwrap_or(0);
        let listed = std::mem::take(&mut self.entries);
        let mut items: Vec<TagTableRow> = Vec::with_capacity(rows.len() + 1);
        for row in rows {
            if row.deleted {
                self.entries.push(Entry::Deleted);
                items.push(ui_row(items.len(), open, row, false, None, (false, false)));
                continue;
            }
            let selected = self.selected.as_ref() == Some(&row.path);
            let depth = row.depth;
            let editor = self
                .editing
                .as_ref()
                .filter(|editor| *editor.node() == row.path);
            // The card left on screen by a click below it, or else the
            // selected row's, while open.
            let card_here = match &self.closing {
                Some(closing) => *closing == row.path,
                None => selected && self.card_open,
            };
            let card = if card_here && editor.is_none() {
                let findings: Vec<&Finding> = match results.as_deref() {
                    Some(results) if row.missing => missing_findings(results, open.id, &row.path),
                    Some(results) => results.findings_at(open.id, &row.path),
                    None => Vec::new(),
                };
                let card = if row.missing {
                    results
                        .as_deref()
                        .and_then(|results| match &findings.first()?.place {
                            Place::Missing { target, tag } => {
                                tags::missing_card(&open.file, target, *tag, Definitions::bundled())
                                    .map(|card| {
                                        card.with_findings(&findings)
                                            .with_profiles(results.options().profile_ids())
                                    })
                            }
                            Place::Element(_) => None,
                        })
                } else {
                    tags::card(&open.file, &row.path, dictionaries, Definitions::bundled()).map(
                        |card| match &results {
                            Some(results) => card
                                .with_findings(&findings)
                                .with_profiles(results.options().profile_ids()),
                            None => card,
                        },
                    )
                };
                if card.is_some()
                    && let Some(results) = results.as_deref()
                {
                    self.card_fixes = card_fixes(workspace, results, open.id, &findings);
                }
                card
            } else {
                None
            };
            let can = if row.kind == TagRowKind::Item || row.missing {
                (false, false)
            } else {
                (
                    workspace.can_edit_value(open.id, &row.path),
                    workspace.can_delete(open.id, &row.path),
                )
            };
            self.entries.push(if row.missing {
                Entry::Missing(row.path.clone())
            } else {
                Entry::Row(row.path.clone())
            });
            items.push(ui_row(items.len(), open, row, selected, editor, can));
            if let Some(editor) = editor {
                self.entries.push(Entry::Editor);
                items.push(editor_row(items.len(), depth, editor));
            } else if let Some(card) = card {
                self.entries.push(Entry::Card);
                items.push(card_row(items.len(), depth));
                self.card = Some(card);
            }
        }
        if std::mem::take(&mut self.relist) {
            self.model.set_vec(items);
        } else {
            update_in_place(&self.model, &listed, &self.entries, items);
        }
    }
}

/// The most cells [`update_in_place`] compares the changed part of the
/// list in, past which it lists every row afresh.
const MOST_COMPARED: usize = 1 << 18;

/// Makes `model`, listing `listed`, hold `items`, listing `entries`. Only
/// what changed is changed, so the rows that stay keep their instances on
/// screen: the window counts the clicks of a double-click only on one
/// instance, and a row built again between the two clicks takes the second
/// for a first (Bug 752). Entries are matched by what they show: a card or
/// an editor opening or closing is that one entry inserted or removed, and
/// a row whose data changed, its index included, is updated in place.
fn update_in_place(
    model: &VecModel<TagTableRow>,
    listed: &[Entry],
    entries: &[Entry],
    items: Vec<TagTableRow>,
) {
    if model.row_count() != listed.len() || items.len() != entries.len() {
        model.set_vec(items);
        return;
    }
    // What starts and ends the two lists the same is kept; the part
    // between is matched by its longest common run of entries.
    let prefix = listed
        .iter()
        .zip(entries)
        .take_while(|(old, new)| old == new)
        .count();
    let suffix = listed[prefix..]
        .iter()
        .rev()
        .zip(entries[prefix..].iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    let old = &listed[prefix..listed.len() - suffix];
    let new = &entries[prefix..entries.len() - suffix];
    if old.len().saturating_mul(new.len()) > MOST_COMPARED {
        model.set_vec(items);
        return;
    }
    let mut steps = Vec::with_capacity(listed.len().max(entries.len()));
    steps.extend(std::iter::repeat_n(Step::Keep, prefix));
    steps.extend(matched(old, new));
    steps.extend(std::iter::repeat_n(Step::Keep, suffix));

    let mut at = 0;
    let mut items = items.into_iter();
    for step in steps {
        match step {
            Step::Keep => {
                let item = items.next().unwrap_or_default();
                if model.row_data(at).as_ref() != Some(&item) {
                    model.set_row_data(at, item);
                }
                at += 1;
            }
            Step::Remove => {
                model.remove(at);
            }
            Step::Insert => {
                model.insert(at, items.next().unwrap_or_default());
                at += 1;
            }
        }
    }
}

/// One step from the entries listed to the new ones, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The next entry stays, its data updated.
    Keep,
    /// The next entry listed goes.
    Remove,
    /// The next new entry comes.
    Insert,
}

/// The steps from `old` to `new` that keep their longest common run.
fn matched(old: &[Entry], new: &[Entry]) -> Vec<Step> {
    let (n, m) = (old.len(), new.len());
    // `longest[i * (m + 1) + j]`: the longest common run of `old[i..]` and
    // `new[j..]`.
    let mut longest = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            longest[i * (m + 1) + j] = if old[i] == new[j] {
                longest[(i + 1) * (m + 1) + j + 1] + 1
            } else {
                longest[(i + 1) * (m + 1) + j].max(longest[i * (m + 1) + j + 1])
            };
        }
    }
    let mut steps = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            steps.push(Step::Keep);
            i += 1;
            j += 1;
        } else if j == m
            || (i < n && longest[(i + 1) * (m + 1) + j] >= longest[i * (m + 1) + j + 1])
        {
            steps.push(Step::Remove);
            i += 1;
        } else {
            steps.push(Step::Insert);
            j += 1;
        }
    }
    steps
}

/// The fixes of `findings`, warnings of `file` on one card, in their order:
/// one per warning whose fix is clear, with "Fix all of this kind" where
/// more than one open file raises it.
fn card_fixes(
    workspace: &Workspace,
    results: &Results,
    file: FileId,
    findings: &[&Finding],
) -> Vec<CardFix> {
    findings
        .iter()
        .enumerate()
        .filter_map(|(entry, finding)| {
            let fix = fix_for(workspace, file, finding)?;
            let all = fix_all_plan(workspace, results, file, finding).filter(FixAllPlan::offered);
            Some(CardFix {
                entry,
                file,
                finding: (*finding).clone(),
                fix,
                all,
            })
        })
        .collect()
}

/// The findings of the missing attribute whose row is at `path` of `file`:
/// a DICOM rule's and a profile rule's may both find it missing.
fn missing_findings<'r>(results: &'r Results, file: FileId, path: &NodePath) -> Vec<&'r Finding> {
    let Some(tag) = path.levels.last().map(|level| level.tag) else {
        return Vec::new();
    };
    let item = path.parent();
    results
        .missing_in(file)
        .into_iter()
        .filter(|finding| {
            matches!(&finding.place, Place::Missing { target, tag: missing }
                if *missing == tag && target.item == item)
        })
        .collect()
}

/// The entry under the value being edited, at `index`, under a row at
/// `depth`: the hint, the warning or the reason, and whether the value is
/// blocked and may be written anyway, or carries a warning.
fn editor_row(index: usize, depth: usize, editor: &ValueEditor) -> TagTableRow {
    TagTableRow {
        index: index as i32,
        kind: UiRowKind::Editor,
        depth: depth as i32,
        value: editor.message().into(),
        blocked: editor.is_blocked(),
        warning: editor.warning().is_some(),
        can_override: editor.can_override(),
        can_switch_charset: editor.offers_switch(),
        ..TagTableRow::default()
    }
}

/// The entry of the info card, at `index`, under a row at `depth`.
fn card_row(index: usize, depth: usize) -> TagTableRow {
    TagTableRow {
        index: index as i32,
        kind: UiRowKind::Card,
        depth: depth as i32,
        ..TagTableRow::default()
    }
}

/// `row` as the window draws it, at `index`; `editor` when its value is
/// being edited, and whether its value can be edited in place and it can be
/// deleted.
fn ui_row(
    index: usize,
    open: &OpenFile,
    row: TagRow,
    selected: bool,
    editor: Option<&ValueEditor>,
    (can_edit, can_delete): (bool, bool),
) -> TagTableRow {
    let item_label = if row.kind == TagRowKind::Item {
        let parent = row
            .path
            .parent()
            .and_then(|sequence| sequence.element(&open.file).map(|e| e.tag))
            .map(tags::rows::tag_text)
            .unwrap_or_default();
        format!("{} of {parent}", row.name)
    } else {
        String::new()
    };
    TagTableRow {
        index: index as i32,
        kind: match row.kind {
            TagRowKind::Element => UiRowKind::Element,
            TagRowKind::Sequence => UiRowKind::Sequence,
            TagRowKind::Item => UiRowKind::Item,
        },
        depth: row.depth as i32,
        tag: row.tag.into(),
        name: row.name.into(),
        keyword: row.keyword.into(),
        creator: row.creator.into(),
        vr: row.vr.into(),
        vm: row.vm.into(),
        length: row.length.into(),
        value: row.value.into(),
        value_kind: match row.value_kind {
            ValueKind::Plain => TagValueKind::Plain,
            ValueKind::Empty => TagValueKind::Empty,
            ValueKind::Summary => TagValueKind::Summary,
            ValueKind::Dash => TagValueKind::Dash,
        },
        has_caret: row.has_caret,
        open: row.open,
        item_label: item_label.into(),
        selected,
        pending: row.old_value.is_some(),
        old_value: row.old_value.unwrap_or_default().into(),
        overridden: row.overridden,
        deleted: row.deleted,
        editing: editor.is_some(),
        edit_text: editor.map(|e| e.text().into()).unwrap_or_default(),
        blocked: editor.is_some_and(ValueEditor::is_blocked),
        warning: editor.is_some_and(|e| e.warning().is_some()),
        can_override: false,
        can_switch_charset: false,
        can_edit,
        can_delete,
        can_open_beam: in_beam(&open.file, &row.path),
        issue_label: row
            .issue
            .as_ref()
            .map(|issue| issue.label.clone())
            .unwrap_or_default()
            .into(),
        issue_tooltip: row
            .issue
            .map(|issue| issue.tooltip)
            .unwrap_or_default()
            .into(),
        missing: row.missing,
        inside_count: row.inside as i32,
        inside_label: inside_label(row.inside).into(),
    }
}

/// (300A,00B0) Beam Sequence.
const BEAM_SEQUENCE: u32 = 0x300A_00B0;

/// Whether `path` is an item of the Beam Sequence of a photon or electron
/// RT Plan, or lies in one: its row's context menu opens the beam's-eye
/// view on that beam (SE-78).
fn in_beam(file: &sigiledit_dicom::DicomFile, path: &NodePath) -> bool {
    path.part == Part::Body
        && path
            .levels
            .first()
            .is_some_and(|level| level.tag == BEAM_SEQUENCE && level.item.is_some())
        && sigiledit_model::rt::plan::is_editable(file)
}

/// What the marker of a closed sequence or item with `count` warnings
/// below it says: *1 warning inside*, *3 warnings inside*; empty for none.
fn inside_label(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => "1 warning inside".to_owned(),
        n => format!("{n} warnings inside"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        FakeLinks, FakePicker, SessionDir, exists, find, open_session, open_session_with_links,
    };
    use crate::ui::{AppWindow, ThemeChoice};
    use i_slint_backend_testing::ElementHandle;
    use i_slint_core::items::AccessibleRole;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition, Model};
    use test_corpus::{DEFAULT_SEED, LARGE_RTSTRUCT, acme_dictionary_csv, tag_tree_session};

    /// A folder holding the tag-tree session in `patient/`.
    fn tag_tree_dir(test: &str) -> SessionDir {
        let dir = SessionDir::empty(test);
        test_corpus::write_files(tag_tree_session(DEFAULT_SEED), &dir.path("patient")).unwrap();
        dir
    }

    /// Selects the patient tree row labelled `label`, as a click does.
    fn select(window: &AppWindow, label: &str) {
        let index = window
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible == label)
            .unwrap_or_else(|| panic!("a tree row {label:?}"))
            .index;
        window.invoke_tree_row_clicked(index);
        slint::platform::update_timers_and_animations();
    }

    fn rows(window: &AppWindow) -> Vec<TagTableRow> {
        window.get_tag_rows().iter().collect()
    }

    /// The tag table's rows that are built.
    fn built(window: &AppWindow) -> Vec<ElementHandle> {
        ElementHandle::find_by_element_type_name(window, "TagRowView")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::ListItem))
            .collect()
    }

    /// Scrolls the tag table by `dy` with the mouse wheel.
    fn scroll(window: &AppWindow, dy: f32) {
        let table = find(window, "Tag table");
        let (at, size) = (table.absolute_position(), table.size());
        window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
                delta_x: 0.0,
                delta_y: dy,
            });
        slint::platform::update_timers_and_animations();
    }

    /// Scrolls the tag table down until an element labelled `label` is
    /// built and clear of the table's bottom edge, or the table scrolls no
    /// further, and returns it.
    fn reveal(window: &AppWindow, label: &str) -> ElementHandle {
        let mut last = None;
        for _ in 0..200 {
            if let Some(element) = ElementHandle::find_by_accessible_label(window, label).next() {
                let table = find(window, "Tag table");
                let bottom = table.absolute_position().y + table.size().height;
                let top = element.absolute_position().y;
                if top + element.size().height <= bottom - 28.0 || last == Some(top) {
                    return element;
                }
                last = Some(top);
            }
            scroll(window, -84.0);
        }
        panic!("no element labelled {label:?} after scrolling");
    }

    const STRUCTURE_SET: &str = "(300C,0060) Referenced Structure Set Sequence";

    #[test]
    fn only_the_rows_on_screen_are_built_for_the_large_rtstruct() {
        let dir = tag_tree_dir("tags-large");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let name = LARGE_RTSTRUCT.rsplit('/').next().unwrap();
        select(window, &format!("{name}, 1 of 1"));
        window.invoke_expand_all_sequences();
        slint::platform::update_timers_and_animations();

        let all = rows(window);
        assert!(all.len() > 5_000, "{} rows", all.len());
        assert!(all.iter().filter(|r| r.has_caret).all(|r| r.open));
        let count = built(window).len();
        assert!(count > 0 && count < 40, "{count} rows built");

        // Scrolled to the bottom, still only the rows in view are built,
        // and the last row is one of them.
        let last = all.last().unwrap();
        let last_label = format!("{} {}", last.tag, last.name);
        for _ in 0..400 {
            scroll(window, -2_000.0);
            if exists(window, &last_label) {
                break;
            }
        }
        let count = built(window).len();
        assert!(count > 0 && count < 40, "{count} rows built at the bottom");
        assert!(
            built(window)
                .iter()
                .any(|row| row.accessible_label().as_deref() == Some(last_label.as_str())),
            "the last row, {last_label}, is built"
        );
    }

    #[test]
    fn the_caret_opens_and_closes_one_sequence_or_item() {
        let dir = tag_tree_dir("tags-caret");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        let closed = rows(window).len();
        let sequence = rows(window)
            .into_iter()
            .find(|r| r.tag == "(300C,0060)")
            .unwrap();
        assert_eq!(
            (sequence.kind, sequence.value.as_str(), sequence.open),
            (UiRowKind::Sequence, "1 item", false)
        );

        reveal(window, &format!("Expand {STRUCTURE_SET}"))
            .mock_single_click(PointerEventButton::Left);
        assert_eq!(rows(window).len(), closed + 1);
        reveal(window, "Expand Item 1 of (300C,0060)").mock_single_click(PointerEventButton::Left);
        // The item's two elements: Referenced SOP Class and Instance UIDs.
        let open = rows(window);
        assert_eq!(open.len(), closed + 3);
        let item = open.iter().position(|r| r.kind == UiRowKind::Item).unwrap();
        assert_eq!(
            (
                open[item].depth,
                open[item + 1].depth,
                open[item + 1].tag.as_str()
            ),
            (1, 2, "(0008,1150)")
        );

        // Indented 18 px per level: the sequence's caret, then its item's.
        let x = |label: &str| find(window, label).absolute_position().x;
        let sequence_x = x(&format!("Collapse {STRUCTURE_SET}"));
        let item_x = x("Collapse Item 1 of (300C,0060)");
        assert!(
            (item_x - sequence_x - 18.0).abs() < 0.5,
            "{sequence_x} {item_x}"
        );

        find(window, &format!("Collapse {STRUCTURE_SET}"))
            .mock_single_click(PointerEventButton::Left);
        assert_eq!(rows(window).len(), closed);
    }

    #[test]
    fn the_header_row_stays_in_place_while_rows_scroll() {
        let dir = tag_tree_dir("tags-header");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        let header = || find(window, "Tag · Name").absolute_position().y;
        let first_row = || {
            built(window)
                .iter()
                .map(|row| row.absolute_position().y)
                .fold(f32::INFINITY, f32::min)
        };
        let (header_before, row_before) = (header(), first_row());
        scroll(window, -200.0);
        assert_eq!(header(), header_before);
        assert!(first_row() <= row_before, "the rows scrolled");
        assert!(
            !exists(window, "(0002,0000) File Meta Information Group Length"),
            "the first row scrolled out of view"
        );

        // Another file is shown from its first row.
        select(window, "rtplan-01.dcm, 1 of 1");
        assert!(exists(
            window,
            "(0002,0000) File Meta Information Group Length"
        ));
    }

    #[test]
    fn a_selected_series_shows_its_first_instance() {
        let dir = tag_tree_dir("tags-series");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        assert!(rows(window).is_empty());
        select(window, "CT-Sim · 3 instances, CT");
        let first = session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        assert_eq!(session.shown_file(), Some(first));
        assert!(rows(window).iter().any(|r| r.tag == "(0029,0010)"));
    }

    #[test]
    fn what_is_open_is_kept_per_file() {
        let dir = tag_tree_dir("tags-per-file");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        reveal(window, &format!("Expand {STRUCTURE_SET}"))
            .mock_single_click(PointerEventButton::Left);
        let plan_rows = rows(window).len();

        select(window, "ct-001.dcm, 1 of 3");
        assert!(rows(window).iter().all(|r| !r.open), "the CT starts closed");
        window.invoke_expand_all_sequences();
        assert!(rows(window).iter().any(|r| r.open));

        select(window, "rtplan-01.dcm, 1 of 1");
        assert_eq!(rows(window).len(), plan_rows);
        window.invoke_collapse_all_sequences();
        assert!(rows(window).iter().all(|r| r.depth == 0));
        select(window, "ct-001.dcm, 1 of 3");
        assert!(
            rows(window).iter().any(|r| r.depth > 0),
            "the CT stays open"
        );
    }

    #[test]
    fn the_table_fits_the_tag_panel_at_the_minimum_window_in_both_themes() {
        let dir = tag_tree_dir("tags-fit");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            select(window, "ct-001.dcm, 1 of 3");
            window.invoke_expand_all_sequences();
            slint::platform::update_timers_and_animations();
            let panel = find(window, "Tag panel");
            let (panel_at, panel_size) = (panel.absolute_position(), panel.size());
            let rows = built(window);
            assert!(!rows.is_empty(), "{theme:?}");
            for element in rows
                .iter()
                .chain([&find(window, "Tag · Name"), &find(window, "Value")])
            {
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}");
                assert!(at.x >= panel_at.x, "{theme:?}: {at:?}");
                assert!(
                    at.x + size.width <= panel_at.x + panel_size.width + 0.5,
                    "{theme:?}: {:?} at {at:?} is wider than the panel",
                    element.accessible_label()
                );
            }
        }
    }

    #[test]
    fn the_keywords_switch_shows_keywords() {
        let dir = tag_tree_dir("tags-keywords");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        assert!(exists(window, "(0008,0016) SOP Class UID"));
        window.set_show_keywords(true);
        slint::platform::update_timers_and_animations();
        assert!(exists(window, "Tag · Keyword"));
        assert!(exists(window, "(0008,0016) SOPClassUID"));
        assert!(!exists(window, "(0008,0016) SOP Class UID"));
    }

    #[test]
    fn a_private_dictionary_names_the_rows() {
        let dir = tag_tree_dir("tags-dictionary");
        std::fs::write(dir.path("acme.csv"), acme_dictionary_csv()).unwrap();
        let picker = Rc::new(FakePicker {
            dictionary: vec![dir.path("acme.csv")],
            ..FakePicker::default()
        });
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        let site = |window: &AppWindow| {
            rows(window)
                .into_iter()
                .find(|r| r.tag == "(0029,1001)")
                .unwrap()
        };
        assert_eq!(site(window).name, "Private");
        assert_eq!(site(window).creator, "ACME RT 1.0");
        reveal(window, "(0029,1001) Private");

        window.invoke_load_private_dictionary();
        slint::platform::update_timers_and_animations();
        assert_eq!(site(window).name, "Acme Site Name");
        reveal(window, "(0029,1001) Acme Site Name");
        assert!(!exists(window, "Private dictionary not loaded"));
        assert_eq!(session.workspace().private_dictionaries().len(), 4);
    }

    /// Each row as its depth, its tag or item label, and whether it is
    /// open.
    fn outline(window: &AppWindow) -> Vec<(i32, String, bool)> {
        rows(window)
            .into_iter()
            .map(|r| {
                let label = if r.tag.is_empty() { r.name } else { r.tag };
                (r.depth, label.to_string(), r.open)
            })
            .collect()
    }

    fn line(depth: i32, label: &str, open: bool) -> (i32, String, bool) {
        (depth, label.to_owned(), open)
    }

    /// What `300A,011E` shows in the RTPLAN: both beams' first control
    /// point's Gantry Angle, and the sequences and items above them, open.
    fn gantry_outline() -> Vec<(i32, String, bool)> {
        vec![
            line(0, "(300A,00B0)", true),
            line(1, "Item 1", true),
            line(2, "(300A,0111)", true),
            line(3, "Item 1", true),
            line(4, "(300A,011E)", false),
            line(1, "Item 2", true),
            line(2, "(300A,0111)", true),
            line(3, "Item 1", true),
            line(4, "(300A,011E)", false),
        ]
    }

    /// Types `text` into the *Search tags* field, as each keystroke does.
    fn search(window: &AppWindow, text: &str) {
        window.invoke_tag_filter_edited(text.into());
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn the_search_field_lists_only_matches_and_the_sequences_above_them() {
        let dir = tag_tree_dir("tags-filter");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        search(window, "300A,011E");
        assert_eq!(outline(window), gantry_outline());
        let angles: Vec<_> = rows(window)
            .into_iter()
            .filter(|r| r.tag == "(300A,011E)")
            .map(|r| r.value.to_string())
            .collect();
        assert_eq!(angles, test_corpus::GANTRY_ANGLES);
        assert!(exists(window, "(300A,011E) Gantry Angle"));

        // A shorter text, a partial tag number: Number of Control Points,
        // and each control point's index and Gantry Angle.
        search(window, "300A,011");
        let tags: Vec<_> = rows(window)
            .into_iter()
            .filter(|r| r.kind == UiRowKind::Element)
            .map(|r| r.tag.to_string())
            .collect();
        let beam = ["(300A,0110)", "(300A,0112)", "(300A,011E)", "(300A,0112)"];
        assert_eq!(tags, [beam, beam].concat());
        search(window, "gantry angle");
        assert_eq!(outline(window), gantry_outline());
    }

    #[test]
    fn clearing_the_field_shows_the_tree_as_it_was() {
        let dir = tag_tree_dir("tags-filter-clear");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        reveal(window, &format!("Expand {STRUCTURE_SET}"))
            .mock_single_click(PointerEventButton::Left);
        let before = rows(window);
        assert!(before.iter().any(|r| r.open));

        search(window, "300A,011E");
        assert_ne!(rows(window), before);
        // A caret click while filtered changes nothing, now or after.
        let filtered = rows(window);
        window.invoke_tag_caret_clicked(0);
        window.invoke_tag_caret_clicked(2);
        assert_eq!(rows(window), filtered);

        search(window, "");
        assert_eq!(rows(window), before);
        search(window, "300A,011E");
        search(window, "   ");
        assert_eq!(rows(window), before);
    }

    #[test]
    fn the_filter_stays_when_another_file_is_shown() {
        let dir = tag_tree_dir("tags-filter-stays");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        search(window, "300A,011E");
        assert!(rows(window).is_empty(), "the CT has no beams");

        select(window, "rtplan-01.dcm, 1 of 1");
        assert_eq!(outline(window), gantry_outline());
        select(window, "ct-001.dcm, 1 of 3");
        search(window, "acme site");
        assert!(rows(window).is_empty(), "no dictionary names it yet");
        // The reservations' values match; the creator column of the
        // elements in their blocks does not.
        search(window, "acme rt");
        let shown = rows(window);
        assert_eq!(shown[0].tag, "(0029,0010)");
        assert!(
            shown
                .iter()
                .filter(|r| r.kind == UiRowKind::Element)
                .all(|r| r.tag == "(0029,0010)"),
            "{:?}",
            outline(window)
        );
    }

    #[test]
    fn a_search_with_no_matches_says_so() {
        let dir = tag_tree_dir("tags-filter-none");
        let session = open_session(Rc::default());
        let window = session.window();
        // Nothing shown: nothing to say.
        search(window, "zzzz");
        assert!(!exists(window, "No tags match “zzzz”"));

        session.open_paths(vec![dir.path("patient")]);
        select(window, "rtplan-01.dcm, 1 of 1");
        assert!(rows(window).is_empty());
        assert!(exists(window, "No tags match “zzzz”"));
        assert!(built(window).is_empty());

        search(window, " zzzz9 ");
        assert!(exists(window, "No tags match “zzzz9”"));
        search(window, "");
        assert!(!exists(window, "No tags match “zzzz9”"));
        assert!(!built(window).is_empty());
    }

    #[test]
    fn the_field_and_notice_fit_the_minimum_window_in_both_themes() {
        let dir = tag_tree_dir("tags-filter-fit");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            select(window, "rtplan-01.dcm, 1 of 1");
            search(window, "no such tag anywhere in this file");
            let inside = |element: &ElementHandle, at: LogicalPosition, w: f32, h: f32| {
                let (pos, size) = (element.absolute_position(), element.size());
                let label = element.accessible_label();
                assert!(
                    size.width > 0.0 && size.height > 0.0,
                    "{theme:?}: {label:?}"
                );
                assert!(
                    pos.x >= at.x
                        && pos.y >= at.y
                        && pos.x + size.width <= at.x + w + 0.5
                        && pos.y + size.height <= at.y + h + 0.5,
                    "{theme:?}: {label:?} at {pos:?}, {size:?}"
                );
            };
            let field = find(window, "Search tags");
            inside(&field, LogicalPosition::new(0.0, 0.0), 1024.0, 700.0);
            let notice = find(window, "No tags match “no such tag anywhere in this file”");
            let panel = find(window, "Tag panel");
            let (at, size) = (panel.absolute_position(), panel.size());
            inside(&notice, at, size.width, size.height);
            inside(
                &find(window, "Dark theme"),
                LogicalPosition::new(0.0, 0.0),
                1024.0,
                700.0,
            );
            assert!(
                field.absolute_position().x + field.size().width
                    <= find(window, "Dark theme").absolute_position().x,
                "{theme:?}: the field is left of the theme switch"
            );
        }
    }

    #[test]
    fn a_dictionary_that_cannot_be_read_is_reported() {
        let dir = tag_tree_dir("tags-dictionary-bad");
        let picker = Rc::new(FakePicker {
            dictionary: vec![dir.path("missing.csv")],
            ..FakePicker::default()
        });
        let session = open_session(picker);
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        let before = rows(window);

        window.invoke_load_private_dictionary();
        slint::platform::update_timers_and_animations();
        assert!(exists(window, "Private dictionary not loaded"));
        assert!(exists(window, "missing.csv: Could not read file"));
        assert_eq!(rows(window), before);
        assert!(session.workspace().private_dictionaries().is_empty());
    }

    const GANTRY: &str = "(300A,011E) Gantry Angle";

    /// Opens Beam Sequence › Item 1 › Control Point Sequence › Item 1 by
    /// their carets, so the first Gantry Angle row is listed.
    fn open_gantry(window: &AppWindow) {
        for caret in [
            "Expand (300A,00B0) Beam Sequence",
            "Expand Item 1 of (300A,00B0)",
            "Expand (300A,0111) Control Point Sequence",
            "Expand Item 1 of (300A,0111)",
        ] {
            reveal(window, caret).mock_single_click(PointerEventButton::Left);
        }
    }

    /// Clicks the row labelled `label`, scrolling to it, after the
    /// double-click interval, so two clicks in a row are not a double-click.
    fn click_row(window: &AppWindow, label: &str) {
        settle();
        reveal(window, label).mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
    }

    /// The model index of the first row with `tag`.
    fn index_of(window: &AppWindow, tag: &str) -> usize {
        rows(window).iter().position(|r| r.tag == tag).unwrap()
    }

    /// The model indexes of the card entries.
    fn cards(window: &AppWindow) -> Vec<usize> {
        rows(window)
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind == UiRowKind::Card)
            .map(|(index, _)| index)
            .collect()
    }

    /// The card, scrolled into view.
    fn card_element(window: &AppWindow) -> ElementHandle {
        for _ in 0..40 {
            if let Some(card) = ElementHandle::find_by_accessible_label(window, "Tag info card")
                .next()
                .filter(|card| {
                    let table = find(window, "Tag table");
                    card.absolute_position().y + card.size().height
                        <= table.absolute_position().y + table.size().height
                })
            {
                return card;
            }
            scroll(window, -84.0);
        }
        panic!("no tag info card in view");
    }

    /// The RTPLAN shown, its first Gantry Angle listed.
    fn plan_with_gantry(session: &crate::Session) {
        select(session.window(), "rtplan-01.dcm, 1 of 1");
        open_gantry(session.window());
    }

    #[test]
    fn a_click_opens_the_card_directly_under_the_row_at_its_depth() {
        let dir = tag_tree_dir("card-under");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        assert!(cards(window).is_empty(), "no card before a click");

        click_row(window, GANTRY);
        let at = index_of(window, "(300A,011E)");
        let all = rows(window);
        assert_eq!(cards(window), [at + 1]);
        assert!(all[at].selected);
        assert_eq!((all[at + 1].depth, all[at].depth), (4, 4));
        assert_eq!(all.iter().filter(|r| r.selected).count(), 1);
        assert_eq!(window.get_tag_card().name, "Gantry Angle");
        assert_eq!(window.get_tag_card().type_chip, "Type 1C here");

        // Drawn right under the row, in its band, and indented to the
        // row's depth: 8 px plus 18 px per level.
        let card = card_element(window);
        let row = find(window, GANTRY);
        let (row_at, row_size) = (row.absolute_position(), row.size());
        let card_at = card.absolute_position();
        assert!(
            (card_at.y - (row_at.y + row_size.height) - 8.0).abs() < 0.5,
            "{card_at:?} under {row_at:?}"
        );
        assert!(
            (card_at.x - (row_at.x + 8.0 + 4.0 * 18.0)).abs() < 0.5,
            "{card_at:?} indented from {row_at:?}"
        );
        assert!(exists(window, "Bundled standard: DICOM 2026c"));
    }

    #[test]
    fn one_card_at_a_time_and_a_second_click_closes_it() {
        let dir = tag_tree_dir("card-one");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        click_row(window, GANTRY);
        assert_eq!(cards(window).len(), 1);

        // Another row: the card moves to it.
        click_row(window, "(300A,0110) Number of Control Points");
        let at = index_of(window, "(300A,0110)");
        assert_eq!(cards(window), [at + 1]);
        assert_eq!(window.get_tag_card().name, "Number of Control Points");

        // The selected row again: closed, then open again.
        click_row(window, "(300A,0110) Number of Control Points");
        assert!(cards(window).is_empty());
        assert!(rows(window)[at].selected, "still selected");
        assert_eq!(window.get_tag_card().name, "");
        click_row(window, "(300A,0110) Number of Control Points");
        assert_eq!(cards(window), [at + 1]);

        // An item has no card: selecting one closes it.
        let item = rows(window)
            .iter()
            .position(|r| r.item_label == "Item 1 of (300A,0111)")
            .unwrap();
        window.invoke_tag_row_clicked(item as i32);
        // The card above it stays for the double-click interval, then
        // closes: the item is one row up.
        assert!(rows(window)[item].selected);
        assert_eq!(cards(window).len(), 1);
        settle();
        assert!(cards(window).is_empty());
        let item = item - 1;
        assert!(rows(window)[item].selected);
        window.invoke_tag_row_clicked(item as i32);
        assert!(cards(window).is_empty());
    }

    #[test]
    fn with_auto_open_off_a_click_selects_and_a_double_click_opens() {
        let dir = tag_tree_dir("card-auto-off");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        window.set_auto_open_info(false);

        click_row(window, GANTRY);
        let at = index_of(window, "(300A,011E)");
        assert!(rows(window)[at].selected);
        assert!(cards(window).is_empty());

        window.invoke_tag_row_double_clicked(at as i32);
        assert_eq!(cards(window), [at + 1]);
        // On another row, a double-click selects it and opens its card.
        let number = index_of(window, "(300A,0110)");
        window.invoke_tag_row_double_clicked(number as i32);
        assert_eq!(cards(window), [number + 1]);
    }

    #[test]
    fn a_caret_click_only_opens_or_closes() {
        let dir = tag_tree_dir("card-caret");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        assert!(rows(window).iter().all(|r| !r.selected));
        assert!(cards(window).is_empty());

        click_row(window, GANTRY);
        find(window, "Collapse (300A,0111) Control Point Sequence")
            .mock_single_click(PointerEventButton::Left);
        // The selection stays; its row and card are hidden with the
        // sequence, and show again when it opens.
        assert!(cards(window).is_empty());
        assert!(rows(window).iter().all(|r| !r.selected));
        find(window, "Expand (300A,0111) Control Point Sequence")
            .mock_single_click(PointerEventButton::Left);
        assert_eq!(cards(window), [index_of(window, "(300A,011E)") + 1]);
    }

    #[test]
    fn another_file_clears_the_card() {
        let dir = tag_tree_dir("card-file");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        click_row(window, GANTRY);
        assert_eq!(cards(window).len(), 1);

        select(window, "ct-001.dcm, 1 of 3");
        assert!(cards(window).is_empty());
        assert_eq!(window.get_tag_card().name, "");
        select(window, "rtplan-01.dcm, 1 of 1");
        assert!(cards(window).is_empty());
        assert!(rows(window).iter().all(|r| !r.selected));
    }

    #[test]
    fn a_filter_that_hides_the_row_hides_its_card() {
        let dir = tag_tree_dir("card-filter");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        click_row(window, GANTRY);

        // Still listed: the card stays under it.
        search(window, "300A,011E");
        assert_eq!(cards(window), [index_of(window, "(300A,011E)") + 1]);
        // Hidden: no card.
        search(window, "Beam Name");
        assert!(cards(window).is_empty());
        assert_eq!(window.get_tag_card().name, "");
        // Cleared: the row and its card are back.
        search(window, "");
        assert_eq!(cards(window), [index_of(window, "(300A,011E)") + 1]);
        assert_eq!(window.get_tag_card().name, "Gantry Angle");
    }

    #[test]
    fn the_cards_links_open_through_the_link_opener_and_nothing_else_does() {
        let dir = tag_tree_dir("card-links");
        let links = Rc::new(FakeLinks::default());
        let session = open_session_with_links(Rc::default(), links.clone());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        assert!(window.get_can_open_links());
        click_row(window, GANTRY);
        card_element(window);
        let card = window.get_tag_card();
        assert!(links.opened.borrow().is_empty(), "nothing opens by itself");

        for label in [
            card.ps33_label.as_str(),
            "PS3.6 data dictionary",
            "View on Innolitics",
        ] {
            find(window, label).mock_single_click(PointerEventButton::Left);
        }
        assert_eq!(
            *links.opened.borrow(),
            [
                card.ps33_url.to_string(),
                card.ps36_url.to_string(),
                card.innolitics_url.to_string()
            ]
        );
        assert!(
            card.ps33_url
                .starts_with("https://dicom.nema.org/medical/dicom/2026c/")
        );
        assert!(
            card.innolitics_url
                .starts_with("https://dicom.innolitics.com/")
        );
        // Without the Standard's text, the definition and the condition are
        // citations, which open the Standard's page too.
        if !sigiledit_standard::has_text() {
            for label in [
                format!("Definition: {}", card.definition),
                format!("Condition: {}", card.condition),
            ] {
                find(window, &label).mock_single_click(PointerEventButton::Left);
            }
            assert_eq!(
                links.opened.borrow()[3..],
                [
                    card.definition_url.to_string(),
                    card.condition_url.to_string()
                ]
            );
            assert!(
                card.definition_url
                    .starts_with("https://dicom.nema.org/medical/dicom/2026c/")
            );
        }
        let opened = links.opened.borrow().len();

        // A URL that is not the card's is not opened.
        window.invoke_open_link("https://example.invalid/".into());
        assert_eq!(links.opened.borrow().len(), opened);
        // Nor any once the card is closed.
        click_row(window, GANTRY);
        window.invoke_open_link(card.ps33_url.clone());
        assert_eq!(links.opened.borrow().len(), opened);
    }

    #[test]
    fn the_card_fits_the_tag_panel_at_the_minimum_window_in_both_themes() {
        let dir = tag_tree_dir("card-fit");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            plan_with_gantry(&session);
            click_row(window, GANTRY);
            let card = card_element(window);
            let data = window.get_tag_card();
            let panel = find(window, "Tag panel");
            let (panel_at, panel_size) = (panel.absolute_position(), panel.size());
            let (card_at, card_size) = (card.absolute_position(), card.size());
            assert!(
                card_at.x >= panel_at.x
                    && card_at.x + card_size.width <= panel_at.x + panel_size.width + 0.5,
                "{theme:?}: the card {card_at:?} {card_size:?} is in the panel"
            );
            let definition = if data.definition_url.is_empty() {
                data.definition.to_string()
            } else {
                format!("Definition: {}", data.definition)
            };
            let labels = [
                data.path.to_string(),
                data.name.to_string(),
                data.tag_keyword.to_string(),
                data.type_chip.to_string(),
                format!("VR: {}", data.vr),
                format!("In this file: {}", data.in_this_file),
                definition,
                format!("Condition: {}", data.condition),
                data.ps33_label.to_string(),
                "PS3.6 data dictionary".to_owned(),
                "View on Innolitics".to_owned(),
                data.edition_text.to_string(),
            ];
            for label in &labels {
                // The card's own element: the row above it shows the name
                // too.
                let element = ElementHandle::find_by_accessible_label(window, label)
                    .find(|e| e.absolute_position().y >= card_at.y)
                    .unwrap_or_else(|| panic!("{theme:?}: {label} on the card"));
                let (at, size) = (element.absolute_position(), element.size());
                assert!(
                    size.width > 0.0 && size.height > 0.0,
                    "{theme:?}: {label} is drawn"
                );
                assert!(
                    at.x >= card_at.x
                        && at.x + size.width <= card_at.x + card_size.width + 0.5
                        && at.y >= card_at.y
                        && at.y + size.height <= card_at.y + card_size.height + 0.5,
                    "{theme:?}: {label} at {at:?}, {size:?} is inside the card at {card_at:?}, {card_size:?}"
                );
            }
        }
    }

    /// Presses and releases `key`, as the keyboard does.
    fn press(window: &AppWindow, key: impl Into<slint::SharedString>) {
        let text = key.into();
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        slint::platform::update_timers_and_animations();
    }

    /// The CT with the private block shown, and the row labelled `label`
    /// scrolled into view and selected, as a click does.
    fn ct_with_row(session: &crate::Session, label: &str) {
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        reveal(window, label);
        let tag = label.split(' ').next().unwrap();
        window.invoke_tag_row_clicked(index_of(window, tag) as i32);
        slint::platform::update_timers_and_animations();
        assert!(session.selected_tag().is_some(), "{label} is selected");
    }

    const NAME: &str = "(0010,0010) Patient's Name";

    /// The element labelled `label` inside `parent`.
    fn find_in(parent: &ElementHandle, label: &str) -> ElementHandle {
        let mut found = None;
        parent.visit_descendants(|element| {
            if element.accessible_label().as_deref() == Some(label) {
                found = Some(element);
                return std::ops::ControlFlow::Break(());
            }
            std::ops::ControlFlow::Continue(())
        });
        found.unwrap_or_else(|| panic!("{label:?} in its row"))
    }

    fn row_of(window: &AppWindow, tag: &str) -> TagTableRow {
        rows(window)
            .into_iter()
            .find(|r| r.tag == tag && !r.deleted)
            .unwrap_or_else(|| panic!("a {tag} row"))
    }

    // @req-4.1: Enter starts an edit of the selected row, with its hint;
    // Esc ends it and changes nothing.
    #[test]
    fn enter_opens_the_editor_under_the_selected_row_and_esc_cancels_it() {
        let dir = tag_tree_dir("edit-enter");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        ct_with_row(&session, NAME);
        assert!(window.get_can_edit_value());
        assert_eq!(cards(window).len(), 1, "the card is open");

        press(window, slint::platform::Key::Return);
        let (node, text, message) = session.editing().expect("an edit started");
        assert_eq!(Some(node), session.selected_tag());
        assert_eq!(text, test_corpus::PATIENT_NAME);
        assert!(message.starts_with("PN · up to 64 characters a group · "));
        assert!(message.ends_with("Enter to stage, Esc to cancel"));
        // The editor entry replaces the card, right under the row.
        assert!(cards(window).is_empty());
        let at = index_of(window, "(0010,0010)");
        let all = rows(window);
        assert!(all[at].editing && !all[at].blocked);
        assert_eq!(all[at].edit_text, test_corpus::PATIENT_NAME);
        assert_eq!(all[at + 1].kind, UiRowKind::Editor);
        assert_eq!(all[at + 1].value, message);
        // While editing, the field keeps Enter, Del, Ctrl+Z and Ctrl+Y.
        assert!(window.get_value_editing());
        assert!(!window.get_can_edit_value() && !window.get_can_delete_element());
        assert!(exists(window, "Value of (0010,0010) Patient's Name"));

        // Each keystroke updates the hint in place.
        window.invoke_value_edited("DOE^JANE".into());
        let all = rows(window);
        assert_eq!(all[at + 1].kind, UiRowKind::Editor);
        assert!(
            all[at + 1].value.contains(" · 8/64 · "),
            "{}",
            all[at + 1].value
        );

        press(window, slint::platform::Key::Escape);
        assert!(session.editing().is_none());
        assert!(rows(window).iter().all(|r| r.kind != UiRowKind::Editor));
        assert!(session.workspace().pending().is_empty());
        assert_eq!(
            row_of(window, "(0010,0010)").value,
            test_corpus::PATIENT_NAME
        );
        assert!(!window.get_value_editing());
    }

    // @req-4.1 @req-8.4: Enter stages a value that can be stored; one that
    // cannot stays in the field with its reason.
    #[test]
    fn enter_stages_a_valid_value_and_keeps_a_blocked_one() {
        let dir = tag_tree_dir("edit-stage");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        ct_with_row(&session, "(0018,0050) Slice Thickness");
        window.invoke_edit_value();
        window.invoke_value_edited("abc".into());
        window.invoke_value_enter();
        assert!(session.workspace().pending().is_empty());
        let (_, text, reason) = session.editing().expect("still editing");
        assert_eq!(text, "abc");
        assert!(reason.contains("not a decimal string"), "{reason}");
        let at = index_of(window, "(0018,0050)");
        let all = rows(window);
        assert!(all[at].blocked);
        assert!(all[at + 1].blocked && all[at + 1].can_override);
        assert_eq!(all[at + 1].value, reason);

        window.invoke_value_edited("2.5".into());
        window.invoke_value_enter();
        assert!(session.editing().is_none());
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].description.title, "Set Slice Thickness");
        let row = row_of(window, "(0018,0050)");
        assert!(row.pending && !row.overridden);
        assert_eq!((row.old_value.as_str(), row.value.as_str()), ("2", "2.5"));
        assert!(row.selected, "the row stays selected");
    }

    // @req-8.4: the override asks first, and stores the value as typed.
    #[test]
    fn write_invalid_value_anyway_asks_then_stores_it_in_red() {
        let dir = tag_tree_dir("edit-force");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        ct_with_row(&session, "(0018,0050) Slice Thickness");
        window.invoke_edit_value();
        window.invoke_value_edited("abc".into());
        window.invoke_value_force();
        assert!(exists(window, "Write an invalid value?"));
        assert!(
            window
                .get_override_text()
                .starts_with("\"abc\" breaks the DS rules.")
        );
        assert!(session.workspace().pending().is_empty(), "only asked");
        window.invoke_value_force_confirmed();
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].changes[0].overridden());
        assert!(pending[0].description.lines[0].overridden);
        let row = row_of(window, "(0018,0050)");
        assert!(row.pending && row.overridden);
        assert_eq!(row.value, "abc");
        assert!(session.editing().is_none());
    }

    // @req-4.1: Delete Element deletes the selected element as a pending
    // change, marked in the tag tree; undo puts it back.
    #[test]
    fn del_deletes_the_selected_element_and_marks_its_row() {
        let dir = tag_tree_dir("edit-delete");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        ct_with_row(&session, "(0008,0080) Institution Name");
        assert!(window.get_can_delete_element());
        let before = rows(window).len();

        press(window, slint::platform::Key::Delete);
        let pending = session.workspace().pending().to_vec();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].description.title, "Delete Institution Name");
        assert_eq!(session.selected_tag(), None);
        let all = rows(window);
        assert_eq!(all.len(), before - 1, "the card closed; the row stays");
        let deleted: Vec<_> = all.iter().filter(|r| r.deleted).collect();
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].tag, "(0008,0080)");
        assert_eq!(deleted[0].value, "(deleted)");
        assert_eq!(deleted[0].old_value, "SYNTHETIC");
        assert!(!deleted[0].can_edit && !deleted[0].can_delete);
        // A deleted row cannot be selected.
        window.invoke_tag_row_clicked(deleted[0].index);
        assert_eq!(session.selected_tag(), None);
        assert!(exists(
            window,
            "(0008,0080) Institution Name, pending, deleted"
        ));

        assert!(session.undo());
        assert!(rows(window).iter().all(|r| !r.deleted));
        assert_eq!(row_of(window, "(0008,0080)").value, "SYNTHETIC");
    }

    // @req-8.6 @unit: the Transfer Syntax UID row and its editor entry are
    // drawn in the warning style, with the warning under the field.
    #[test]
    fn a_transfer_syntax_edit_is_drawn_with_its_warning() {
        let dir = tag_tree_dir("edit-transfer-syntax");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        let at = index_of(window, "(0002,0010)");
        window.invoke_tag_row_value_double_clicked(at as i32);
        assert!(session.editing().is_some());
        let all = rows(window);
        assert!(all[at].editing && all[at].warning && !all[at].blocked);
        let entry = &all[at + 1];
        assert_eq!(entry.kind, UiRowKind::Editor);
        assert!(entry.warning && !entry.blocked && !entry.can_override);
        assert_eq!(entry.value, sigiledit_model::TRANSFER_SYNTAX_WARNING);
        // A malformed UID shows its block in place of the warning.
        window.invoke_value_edited("1.2..3".into());
        let all = rows(window);
        assert!(all[at].blocked && !all[at].warning);
        assert!(all[at + 1].blocked && !all[at + 1].warning);
        // Another row has no warning.
        window.invoke_value_cancel();
        let name = index_of(window, "(0010,0010)");
        window.invoke_tag_row_value_double_clicked(name as i32);
        let all = rows(window);
        assert!(all[name].editing && !all[name].warning);
        assert!(!all[name + 1].warning);
    }

    #[test]
    fn edit_value_is_only_for_elements_with_a_text_value() {
        let dir = tag_tree_dir("edit-which");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        window.invoke_expand_all_sequences();
        let all = rows(window);
        let flags = |tag: &str| {
            let row = all.iter().find(|r| r.tag == tag).unwrap();
            (row.can_edit, row.can_delete)
        };
        assert_eq!(flags("(0010,0010)"), (true, true));
        // A sequence, and an OB value, can be deleted but not edited.
        assert_eq!(flags("(0029,1010)"), (false, true));
        assert_eq!(flags("(0028,2000)"), (false, true));
        // Transfer Syntax UID is edited, with its warning (8.6), but never
        // deleted; Pixel Data is neither.
        assert_eq!(flags("(0002,0010)"), (true, false));
        assert_eq!(flags("(7FE0,0010)"), (false, false));
        // An item is not an element.
        let item = all.iter().find(|r| r.kind == UiRowKind::Item).unwrap();
        assert!(!item.can_edit && !item.can_delete);
        window.invoke_tag_row_clicked(item.index);
        assert!(!window.get_can_edit_value() && !window.get_can_delete_element());
        window.invoke_edit_value();
        assert!(session.editing().is_none());
        // The OB row.
        let ob = index_of(window, "(0028,2000)");
        window.invoke_tag_row_clicked(ob as i32);
        assert!(!window.get_can_edit_value() && window.get_can_delete_element());
        window.invoke_tag_row_value_double_clicked(ob as i32);
        assert!(session.editing().is_none());
        // A double-click on a Value cell edits that row.
        let name = index_of(window, "(0010,0010)");
        window.invoke_tag_row_value_double_clicked(name as i32);
        assert!(session.editing().is_some());
        // Clicking another row ends the edit.
        window.invoke_tag_row_clicked(ob as i32);
        assert!(session.editing().is_none());
        assert!(session.workspace().pending().is_empty());
    }

    // 1.12, 1.13: the editor and the override's confirmation fit the
    // minimum window in both themes.
    #[test]
    fn the_editor_and_confirmation_fit_the_minimum_window_in_both_themes() {
        let dir = tag_tree_dir("edit-fit");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            // A meta element, in view at the top of the table.
            ct_with_row(&session, "(0002,0002) Media Storage SOP Class UID");
            window.invoke_edit_value();
            window.invoke_value_edited("1.2..3".into());
            window.invoke_value_enter();
            slint::platform::update_timers_and_animations();
            let panel = find(window, "Tag panel");
            let (panel_at, panel_size) = (panel.absolute_position(), panel.size());
            let reason = session.editing().unwrap().2;
            for label in [
                "Value editor",
                "Value of (0002,0002) Media Storage SOP Class UID",
                reason.as_str(),
                "Cancel",
                "Write invalid value anyway…",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= panel_at.x - 0.5
                        && at.x + size.width <= panel_at.x + panel_size.width + 0.5,
                    "{theme:?}: {label} at {at:?}, {size:?} is in the panel"
                );
            }
            // The field lies over the row's Value column, right of its
            // Length cell and the gap after it; its text starts 6 px in.
            let field = find(window, "Value of (0002,0002) Media Storage SOP Class UID");
            let row = find(window, "(0002,0002) Media Storage SOP Class UID");
            let length = find_in(&row, &row_of(window, "(0002,0002)").length);
            let value_x = length.absolute_position().x + 72.0 + 8.0;
            assert!(
                (field.absolute_position().x - 6.0 - value_x).abs() < 1.0,
                "{theme:?}: the field at {:?}, the Value column at {value_x}",
                field.absolute_position(),
            );
            let row_end = row.absolute_position().x + row.size().width;
            let field_end = field.absolute_position().x + field.size().width + 6.0;
            assert!(
                (field_end - (row_end - 8.0)).abs() < 1.0,
                "{theme:?}: {field_end} {row_end}"
            );
            assert!((field.absolute_position().y - row.absolute_position().y).abs() < 0.5);
            assert_eq!(field.size().height, 28.0);
            window.invoke_value_force();
            slint::platform::update_timers_and_animations();
            for label in ["Write an invalid value?", "Write invalid value"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
        }
    }

    /// The x at which the header's VR, VM, Length and Value start.
    fn header_columns(window: &AppWindow) -> [f32; 4] {
        let table = find(window, "Tag table");
        ["VR", "VM", "Length", "Value"].map(|label| find_in(&table, label).absolute_position().x)
    }

    /// Checks that every built element and sequence row starts its VR, VM,
    /// Length and Value at the header's x, and returns the rows checked.
    /// A cell is found by its text, so VM, Length and Value are checked only
    /// where their text differs from the cells before them.
    fn assert_rows_line_up(window: &AppWindow, keywords: bool, context: &str) -> Vec<TagTableRow> {
        let header = header_columns(window);
        let model = rows(window);
        let mut checked = Vec::new();
        for element in built(window) {
            let label = element.accessible_label().unwrap_or_default();
            let Some(row) = model.iter().find(|r| {
                r.kind != UiRowKind::Item
                    && !r.pending
                    && !r.deleted
                    && label == format!("{} {}", r.tag, if keywords { &r.keyword } else { &r.name })
            }) else {
                continue;
            };
            let earlier = [
                row.tag.as_str(),
                if keywords { &row.keyword } else { &row.name },
                row.creator.as_str(),
            ];
            let cells = [&row.vr, &row.vm, &row.length, &row.value];
            for (at, (text, header_x)) in cells.iter().zip(header).enumerate() {
                let before = earlier
                    .iter()
                    .copied()
                    .chain(cells[..at].iter().map(|c| c.as_str()));
                if text.is_empty() || before.into_iter().any(|t| t == text.as_str()) {
                    continue;
                }
                let x = find_in(&element, text).absolute_position().x;
                assert!(
                    (x - header_x).abs() < 0.5,
                    "{context}: {label} (depth {}): {text:?} at x {x}, its header at {header_x}",
                    row.depth
                );
            }
            checked.push(row.clone());
        }
        assert!(!checked.is_empty(), "{context}: no rows checked");
        checked
    }

    // 3.1 to 3.5: VR, VM, Length and Value are straight columns under their
    // headings, whatever a row's name, value or depth, with names or
    // keywords, at the minimum window and wider.
    #[test]
    fn the_columns_line_up_on_every_row_and_in_the_header() {
        let dir = tag_tree_dir("tags-columns");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        slint::platform::update_timers_and_animations();

        // The top rows hold a short and a very long value, and a short and a
        // long name, so the test sees what used to move the columns.
        let top = assert_rows_line_up(window, false, "top-level rows");
        let length = |text: &str| text.chars().count();
        let values: Vec<usize> = top.iter().map(|r| length(&r.value)).collect();
        let names: Vec<usize> = top.iter().map(|r| length(&r.name)).collect();
        assert!(values.iter().max().unwrap() >= &40, "values {values:?}");
        assert!(values.iter().min().unwrap() <= &12, "values {values:?}");
        assert!(names.iter().max().unwrap() >= &25, "names {names:?}");
        assert!(names.iter().min().unwrap() <= &15, "names {names:?}");
        assert!(top.iter().all(|r| r.depth == 0));

        // Names and keywords: the header and the rows stay where they are.
        let header = header_columns(window);
        window.set_show_keywords(true);
        slint::platform::update_timers_and_animations();
        assert_eq!(header_columns(window), header, "keywords move nothing");
        assert_rows_line_up(window, true, "top-level rows, keywords");
        window.set_show_keywords(false);
        slint::platform::update_timers_and_animations();

        // An item's elements, two levels in, line up with the top level.
        // The columns make room for the deepest tag listed: an item row has
        // none, so an open sequence alone changes nothing.
        assert_eq!(window.get_tag_deepest(), 0);
        reveal(window, &format!("Expand {STRUCTURE_SET}"))
            .mock_single_click(PointerEventButton::Left);
        assert_eq!(window.get_tag_deepest(), 0);
        reveal(window, "Expand Item 1 of (300C,0060)").mock_single_click(PointerEventButton::Left);
        assert_eq!(window.get_tag_deepest(), 2);
        reveal(window, "(0008,1155) Referenced SOP Instance UID");
        slint::platform::update_timers_and_animations();
        let nested = assert_rows_line_up(window, false, "an open item");
        assert!(nested.iter().any(|r| r.depth == 2), "{nested:?}");
        assert!(nested.iter().any(|r| r.depth == 0), "{nested:?}");
        let header_open = header_columns(window);
        window.set_show_keywords(true);
        slint::platform::update_timers_and_animations();
        assert_eq!(header_columns(window), header_open, "keywords move nothing");
        assert_rows_line_up(window, true, "an open item, keywords");
        window.set_show_keywords(false);

        // Wider: *Tag · Name* keeps its fixed default width, and Value
        // takes the rest.
        window
            .window()
            .set_size(slint::LogicalSize::new(1600.0, 900.0));
        slint::platform::update_timers_and_animations();
        assert_vr_at_the_default(window, "1600 × 900");
        let wide = assert_rows_line_up(window, false, "1600 × 900");
        assert!(wide.iter().any(|r| r.depth == 2), "{wide:?}");

        window.invoke_collapse_all_sequences();
        slint::platform::update_timers_and_animations();
        assert_eq!(window.get_tag_deepest(), 0);
        assert_rows_line_up(window, false, "collapsed, 1600 × 900");
    }

    /// Where a top-level row's *Tag · Name* starts: the 8 px padding and
    /// the 14 px caret.
    const START: f32 = 22.0;
    /// The gap between two columns.
    const GAP: f32 = 8.0;

    /// Checks that the header's VR starts after *Tag · Name* at its fixed
    /// default width.
    fn assert_vr_at_the_default(window: &AppWindow, context: &str) {
        let table_x = find(window, "Tag table").absolute_position().x;
        let vr = header_columns(window)[0] - table_x;
        let expected = START + crate::columns::DEFAULT_NAME_WIDTH + GAP;
        assert!(
            (vr - expected).abs() < 0.5,
            "{context}: VR at {vr}, expected {expected}"
        );
    }

    /// Drags the border labelled `label` by `dx`, as the mouse does.
    fn drag_border(window: &AppWindow, label: &str, dx: f32) {
        let border = find(window, label);
        let (at, size) = (border.absolute_position(), border.size());
        let center = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        // The pointer stays in the window.
        border.mock_drag(
            LogicalPosition::new((center.x + dx).max(1.0), center.y),
            PointerEventButton::Left,
        );
        slint::platform::update_timers_and_animations();
    }

    /// Double-clicks the border labelled `label`, as the mouse does.
    fn double_click_border(window: &AppWindow, label: &str) {
        let border = find(window, label);
        let (at, size) = (border.absolute_position(), border.size());
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let button = PointerEventButton::Left;
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        for _ in 0..2 {
            window
                .window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
            window
                .window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        }
        slint::platform::update_timers_and_animations();
    }

    /// Double-clicks at `position` in the window, as the mouse does: two
    /// presses 40 ms apart, well inside the double-click interval.
    fn double_click_at(window: &AppWindow, position: LogicalPosition) {
        let button = PointerEventButton::Left;
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        for _ in 0..2 {
            window
                .window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
            window
                .window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
            // The first click's effects are drawn before the second press,
            // as they are on screen.
            slint::platform::update_timers_and_animations();
        }
    }

    /// A point inside the Value cell of the row labelled `label`, scrolled
    /// into view: a third of the way across the header's Value, and no more
    /// than 24 px in, clear of the scroll bar; halfway down the row.
    fn value_cell(window: &AppWindow, label: &str) -> LogicalPosition {
        let row = reveal(window, label);
        let (at, size) = (row.absolute_position(), row.size());
        let value = find_in(&find(window, "Tag table"), "Value");
        let x = value.absolute_position().x + (value.size().width / 3.0).min(24.0);
        LogicalPosition::new(x, at.y + size.height / 2.0)
    }

    /// A point on the *Tag · Name* cell of the row labelled `label`,
    /// scrolled into view: on its tag, halfway down the row.
    fn name_cell(window: &AppWindow, label: &str) -> LogicalPosition {
        let row = reveal(window, label);
        let tag = label.split(' ').next().unwrap();
        let tag = find_in(&row, tag);
        let (at, size) = (tag.absolute_position(), tag.size());
        LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
    }

    /// Counts the window's `layout-changed`, which saves the settings.
    fn count_layout_changes(window: &AppWindow) -> Rc<std::cell::Cell<usize>> {
        let changes = Rc::new(std::cell::Cell::new(0));
        window.on_layout_changed({
            let changes = changes.clone();
            move || changes.set(changes.get() + 1)
        });
        changes
    }

    const BORDERS: [&str; 4] = [
        "Resize the Tag · Name column",
        "Resize the VR column",
        "Resize the VM column",
        "Resize the Length column",
    ];

    /// The RTPLAN at 1600 × 900, with `Item 1 of (300C,0060)` open, so rows
    /// at depth 0 and depth 2 are built.
    fn rtplan_with_an_open_item(session: &crate::Session) {
        let window = session.window();
        window
            .window()
            .set_size(slint::LogicalSize::new(1600.0, 900.0));
        select(window, "rtplan-01.dcm, 1 of 1");
        reveal(window, &format!("Expand {STRUCTURE_SET}"))
            .mock_single_click(PointerEventButton::Left);
        reveal(window, "Expand Item 1 of (300C,0060)").mock_single_click(PointerEventButton::Left);
        reveal(window, "(0008,1155) Referenced SOP Instance UID");
        slint::platform::update_timers_and_animations();
    }

    fn assert_moved(before: [f32; 4], after: [f32; 4], by: [f32; 4], context: &str) {
        for at in 0..4 {
            assert!(
                (after[at] - before[at] - by[at]).abs() < 0.5,
                "{context}: column {at} from {before:?} to {after:?}, expected moves {by:?}"
            );
        }
    }

    // SE-81: dragging a border sets its column's width; the header, every
    // row at every depth and the field of a value being edited follow it,
    // and Value takes what is left.
    #[test]
    fn dragging_a_border_moves_the_header_and_every_row_together() {
        let dir = tag_tree_dir("columns-drag");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        rtplan_with_an_open_item(&session);
        let changes = count_layout_changes(window);

        let before = header_columns(window);
        drag_border(window, "Resize the Tag · Name column", 40.0);
        let after = header_columns(window);
        assert_moved(before, after, [40.0; 4], "Tag · Name dragged");
        assert_eq!(window.get_tag_columns().name, 252.0);
        assert_eq!(changes.get(), 1, "the drag's end saves the widths");
        let checked = assert_rows_line_up(window, false, "after a drag");
        assert!(checked.iter().any(|r| r.depth == 0), "{checked:?}");
        assert!(checked.iter().any(|r| r.depth == 2), "{checked:?}");

        drag_border(window, "Resize the VR column", 16.0);
        assert_moved(
            after,
            header_columns(window),
            [0.0, 16.0, 16.0, 16.0],
            "VR dragged",
        );
        assert_eq!(window.get_tag_columns().vr, 60.0);
        assert_rows_line_up(window, false, "after a second drag");
        window.set_show_keywords(true);
        slint::platform::update_timers_and_animations();
        assert_rows_line_up(window, true, "after a drag, keywords");
        window.set_show_keywords(false);
        slint::platform::update_timers_and_animations();

        // The field of a value two levels in lies over the header's Value.
        let label = "(0008,1155) Referenced SOP Instance UID";
        let at = index_of(window, "(0008,1155)");
        assert_eq!(rows(window)[at].depth, 2);
        window.invoke_tag_row_value_double_clicked(at as i32);
        slint::platform::update_timers_and_animations();
        assert!(session.editing().is_some());
        let value_x = header_columns(window)[3];
        let field = find(window, &format!("Value of {label}"));
        assert!(
            (field.absolute_position().x - 6.0 - value_x).abs() < 1.0,
            "the field at {:?}, the Value column at {value_x}",
            field.absolute_position()
        );
    }

    // SE-81: a drag stops at the column's smallest width, which leaves the
    // tag whole, and where Value reaches its own.
    #[test]
    fn a_drag_stops_at_the_smallest_widths() {
        let dir = tag_tree_dir("columns-minimum");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        rtplan_with_an_open_item(&session);

        for border in BORDERS {
            drag_border(window, border, -1000.0);
        }
        let narrowest = window.get_tag_columns();
        for (border, width) in
            BORDERS
                .into_iter()
                .zip([narrowest.name, narrowest.vr, narrowest.vm, narrowest.length])
        {
            assert!(width > 10.0, "{border}: {width}");
            // Already at its smallest: a further drag changes nothing.
            drag_border(window, border, -50.0);
            assert_eq!(window.get_tag_columns(), narrowest, "{border}");
        }
        assert!(narrowest.vr < 44.0 && narrowest.vm < 44.0 && narrowest.length < 72.0);

        // Every built row's tag shows whole, before its VR.
        let header = header_columns(window);
        let model = rows(window);
        let mut tags = 0;
        for element in built(window) {
            let label = element.accessible_label().unwrap_or_default();
            let Some(row) = model
                .iter()
                .find(|r| r.kind != UiRowKind::Item && label.starts_with(r.tag.as_str()))
            else {
                continue;
            };
            let tag = find_in(&element, &row.tag);
            let end = tag.absolute_position().x + tag.size().width;
            assert!(end <= header[0] - GAP + 0.5, "{label}: tag ends at {end}");
            tags += 1;
        }
        assert!(tags > 0);
        assert_rows_line_up(window, false, "at the smallest widths");

        // Far right: Value keeps its smallest width.
        drag_border(window, "Resize the Length column", 1000.0);
        let value = find_in(&find(window, "Tag table"), "Value").size().width;
        assert!(
            (value - crate::columns::MIN_VALUE_WIDTH).abs() < 0.5,
            "Value is {value} wide"
        );
        drag_border(window, "Resize the Tag · Name column", 1000.0);
        let value = find_in(&find(window, "Tag table"), "Value").size().width;
        assert!(
            (value - crate::columns::MIN_VALUE_WIDTH).abs() < 0.5,
            "Value is {value} wide"
        );
    }

    // SE-81: *Tag · Name* has a fixed default width, so a name shows beside
    // its tag at the minimum window; Value takes the rest.
    #[test]
    fn a_name_shows_at_the_minimum_window_by_default() {
        let dir = tag_tree_dir("columns-names");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        slint::platform::update_timers_and_animations();

        let header = header_columns(window);
        let model = rows(window);
        let mut names = 0;
        for element in built(window) {
            let label = element.accessible_label().unwrap_or_default();
            let Some(row) = model
                .iter()
                .find(|r| r.kind == UiRowKind::Element && label == format!("{} {}", r.tag, r.name))
            else {
                continue;
            };
            assert_eq!(row.depth, 0);
            let tag = find_in(&element, &row.tag);
            let name = find_in(&element, &row.name);
            let (name_x, name_width) = (name.absolute_position().x, name.size().width);
            assert!(name_width >= 48.0, "{label}: its name is {name_width} wide");
            assert!(
                name_x >= tag.absolute_position().x + tag.size().width,
                "{label}"
            );
            assert!(name_x + name_width <= header[0] - GAP + 0.5, "{label}");
            names += 1;
        }
        assert!(names > 0);
        assert_eq!(
            window.get_tag_columns().name,
            crate::columns::DEFAULT_NAME_WIDTH
        );

        window
            .window()
            .set_size(slint::LogicalSize::new(1600.0, 900.0));
        slint::platform::update_timers_and_animations();
        assert_vr_at_the_default(window, "1600 × 900");
    }

    // SE-81: a double-click on a border puts its column back to its default
    // width, and saves the widths.
    #[test]
    fn double_clicking_a_border_restores_its_default() {
        let dir = tag_tree_dir("columns-reset");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        rtplan_with_an_open_item(&session);
        let defaults = window.get_tag_columns();

        drag_border(window, "Resize the Tag · Name column", 40.0);
        drag_border(window, "Resize the Length column", -20.0);
        let dragged = window.get_tag_columns();
        assert_eq!(dragged.name, defaults.name + 40.0);
        assert_eq!(dragged.length, defaults.length - 20.0);

        let changes = count_layout_changes(window);
        double_click_border(window, "Resize the Tag · Name column");
        let columns = window.get_tag_columns();
        assert_eq!(columns.name, defaults.name);
        assert_eq!(columns.length, dragged.length, "only its own column");
        assert!(changes.get() >= 1);
        assert_vr_at_the_default(window, "after a double-click");

        double_click_border(window, "Resize the Length column");
        assert_eq!(window.get_tag_columns(), defaults);
    }

    // SE-81: each border has its own accessible name, and moves 8 px from
    // the keyboard or an assistive technology's increment and decrement.
    #[test]
    fn each_border_has_a_name_and_moves_from_the_keyboard() {
        let dir = tag_tree_dir("columns-keyboard");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        window
            .window()
            .set_size(slint::LogicalSize::new(1600.0, 900.0));
        slint::platform::update_timers_and_animations();
        for border in BORDERS {
            assert_eq!(
                find(window, border).accessible_role(),
                Some(AccessibleRole::Slider),
                "{border}"
            );
        }
        let changes = count_layout_changes(window);
        let defaults = window.get_tag_columns();

        find(window, "Resize the VR column").invoke_accessible_increment_action();
        assert_eq!(window.get_tag_columns().vr, defaults.vr + 8.0);
        assert_eq!(changes.get(), 1);
        find(window, "Resize the VR column").invoke_accessible_decrement_action();
        assert_eq!(window.get_tag_columns().vr, defaults.vr);
        assert_eq!(changes.get(), 2);

        // A click gives the border the focus; Right and Left move it.
        find(window, "Resize the VM column").mock_single_click(PointerEventButton::Left);
        let clicked = changes.get();
        press(window, slint::platform::Key::RightArrow);
        assert_eq!(window.get_tag_columns().vm, defaults.vm + 8.0);
        assert_eq!(changes.get(), clicked + 1);
        press(window, slint::platform::Key::LeftArrow);
        press(window, slint::platform::Key::LeftArrow);
        assert_eq!(window.get_tag_columns().vm, defaults.vm - 8.0);
        assert_eq!(changes.get(), clicked + 3);
        assert_eq!(window.get_tag_columns().name, defaults.name);
    }

    // 1.12, 1.13: the borders lie in the header, inside the tag panel, at
    // the minimum window in both themes.
    #[test]
    fn the_borders_fit_the_minimum_window_in_both_themes() {
        let dir = tag_tree_dir("columns-fit");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            select(window, "rtplan-01.dcm, 1 of 1");
            let panel = find(window, "Tag panel");
            let (panel_at, panel_size) = (panel.absolute_position(), panel.size());
            let heading = find(window, "VR");
            let mut last = panel_at.x;
            for border in BORDERS {
                let element = find(window, border);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {border}");
                assert!(at.x > last, "{theme:?}: {border} at {at:?}");
                assert!(
                    at.x + size.width <= panel_at.x + panel_size.width,
                    "{theme:?}: {border} at {at:?}"
                );
                assert!(
                    (at.y - heading.absolute_position().y).abs() < 0.5,
                    "{theme:?}: {border} is in the header"
                );
                last = at.x;
            }
        }
    }

    // 4.1, Editing page: the field over a value two levels in lies over the
    // Value column, at the header's Value, and ends where the row does.
    #[test]
    fn the_field_lies_over_the_value_column_at_any_depth() {
        let dir = tag_tree_dir("edit-depth");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "rtplan-01.dcm, 1 of 1");
        reveal(window, &format!("Expand {STRUCTURE_SET}"))
            .mock_single_click(PointerEventButton::Left);
        reveal(window, "Expand Item 1 of (300C,0060)").mock_single_click(PointerEventButton::Left);
        let label = "(0008,1155) Referenced SOP Instance UID";
        reveal(window, label);
        let at = index_of(window, "(0008,1155)");
        assert_eq!(rows(window)[at].depth, 2);
        window.invoke_tag_row_value_double_clicked(at as i32);
        slint::platform::update_timers_and_animations();
        assert!(session.editing().is_some());

        let value_x = header_columns(window)[3];
        let field = find(window, &format!("Value of {label}"));
        assert!(
            (field.absolute_position().x - 6.0 - value_x).abs() < 1.0,
            "the field at {:?}, the Value column at {value_x}",
            field.absolute_position()
        );
        let row = find(window, label);
        let row_end = row.absolute_position().x + row.size().width;
        let field_end = field.absolute_position().x + field.size().width + 6.0;
        assert!(
            (field_end - (row_end - 8.0)).abs() < 1.0,
            "{field_end} {row_end}"
        );
        // The row's own VR, VM and Length stay under their headings.
        let header = header_columns(window);
        let data = row_of(window, "(0008,1155)");
        let vr = find_in(&row, &data.vr).absolute_position().x;
        assert!((vr - header[0]).abs() < 0.5, "{vr} {}", header[0]);
    }

    // 1.12, 1.13, 8.5: the character-set block's buttons and the switch's
    // confirmation fit the minimum window in both themes; the block has no
    // override.
    #[test]
    fn the_character_set_block_and_its_confirmation_fit_the_minimum_window_in_both_themes() {
        let dir = tag_tree_dir("edit-charset-fit");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let session = open_session(Rc::default());
            session.window().invoke_choose_theme(theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            ct_with_row(&session, NAME);
            window.invoke_edit_value();
            window.invoke_value_edited("李^华".into());
            window.invoke_value_enter();
            slint::platform::update_timers_and_animations();
            let reason = session.editing().unwrap().2;
            assert_eq!(
                reason,
                "This file's character set is ISO_IR 100 (Latin-1), which can't store 李 or 华."
            );
            // The entry under the row, scrolled into view.
            reveal(window, "Switch file to UTF-8 (ISO_IR 192)…");
            let panel = find(window, "Tag panel");
            let (panel_at, panel_size) = (panel.absolute_position(), panel.size());
            for label in [
                reason.as_str(),
                "Cancel",
                "Switch file to UTF-8 (ISO_IR 192)…",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(
                    at.x >= panel_at.x - 0.5
                        && at.x + size.width <= panel_at.x + panel_size.width + 0.5,
                    "{theme:?}: {label} at {at:?}, {size:?} is in the panel"
                );
            }
            assert!(!exists(window, "Write invalid value anyway…"));
            window.invoke_switch_to_utf8_requested();
            slint::platform::update_timers_and_animations();
            for label in ["Switch file to UTF-8?", "Switch to UTF-8"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(
                    at.x >= 0.0
                        && at.y >= 0.0
                        && at.x + size.width <= 1024.5
                        && at.y + size.height <= 700.5,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
            }
        }
    }

    #[test]
    fn reveal_opens_the_sequences_above_a_row_and_selects_it_without_a_card() {
        let dir = tag_tree_dir("tags-reveal");
        let mut workspace = Workspace::new();
        workspace.open(&[dir.path("patient")], &sigiledit_model::StdFs);
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap();
        // The first Gantry Angle, inside Beam Sequence › Control Point
        // Sequence.
        let mut everything = TagExpansion::new();
        everything.expand_all(&plan.file);
        let angle = tags::rows(&plan.file, &everything, workspace.private_dictionaries())
            .into_iter()
            .find(|row| row.tag == "(300A,011E)")
            .unwrap()
            .path;
        let mut state = TagTableState::new();
        state.show(&workspace, Some(plan.id));
        assert!(!state.entries.contains(&Entry::Row(angle.clone())));
        let index = state.reveal(&workspace, &angle).expect("the row is listed");
        assert_eq!(state.entries[index], Entry::Row(angle.clone()));
        assert_eq!(state.selected(), Some(&angle));
        assert!(state.card().is_none());
        let row = state.model.row_data(index).unwrap();
        assert!(row.selected);
        assert_eq!(row.tag, "(300A,011E)");
        // With no file shown, nothing is revealed.
        let mut empty = TagTableState::new();
        assert_eq!(empty.reveal(&workspace, &angle), None);
    }

    // @req-4.7: an element added in an item moves what is open, the
    // selection and the edit after it in that item, and nothing else.
    #[test]
    fn an_insert_in_an_item_keeps_what_is_open_and_selected_on_the_same_elements() {
        let dir = SessionDir::new("inserted");
        let mut workspace = sigiledit_model::Workspace::new();
        workspace.open(&[dir.path("patient")], &sigiledit_model::StdFs);
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap()
            .id;
        let mut table = TagTableState::new();
        table.show(&workspace, Some(plan));
        table.expand_all(&workspace);
        let file = &workspace.get(plan).unwrap().file;
        let beams = file
            .body
            .elements
            .iter()
            .position(|e| e.tag == 0x300A_00B0)
            .unwrap();
        let first = NodePath::top(Part::Body, beams, 0x300A_00B0)
            .item_at(0)
            .unwrap();
        let points = first
            .item(file)
            .unwrap()
            .data_set
            .elements
            .iter()
            .position(|e| e.tag == 0x300A_0111)
            .unwrap();
        let cp = first
            .element_at(points, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap();
        let angle = cp.element_at(0, cp.item(file).unwrap().data_set.elements[0].tag);
        let angle = angle.unwrap();
        table.reveal(&workspace, &angle);
        let open_before = table.expansions[&plan].open_count();

        // Added at the first beam's first place.
        table.inserted(plan, Part::Body, Some(&first), 0);
        let moved_cp =
            sigiledit_model::tags::path::shifted(cp.clone(), Part::Body, &first.levels, 0);
        assert_eq!(moved_cp.levels[1].element, points + 1);
        let expansion = &table.expansions[&plan];
        assert!(expansion.is_open(&first));
        assert!(expansion.is_open(&moved_cp));
        assert_eq!(expansion.open_count(), open_before);
        let selected = table.selected().unwrap();
        assert_eq!(selected.levels[1].element, points + 1);
        assert_eq!(selected.levels[2], angle.levels[2]);
        // At the top level, before the beams: the beams move on.
        table.inserted(plan, Part::Body, None, 0);
        assert_eq!(table.selected().unwrap().levels[0].element, beams + 1);
        // Another file's insert changes nothing shown.
        let before = table.selected().cloned();
        table.inserted(FileId(999), Part::Body, None, 0);
        assert_eq!(table.selected().cloned(), before);
    }

    /// The corpus's `name`, alone in a workspace.
    fn corpus_workspace(name: &str) -> Workspace {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let bytes = &corpus.files.iter().find(|f| f.name == name).unwrap().bytes;
        let file =
            sigiledit_dicom::parse_bytes(bytes, sigiledit_dicom::LoadMode::HeaderFirst).unwrap();
        let mut workspace = Workspace::new();
        workspace.add(sigiledit_model::LoadBatch {
            loaded: vec![sigiledit_model::open::Loaded {
                location: sigiledit_model::Location::Disk("/data/rtplan.dcm".into()),
                file,
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    // @req-13.2 @unit: a required attribute the file lacks is listed at its
    // place, reads *(missing)*, cannot be edited, and opens a card naming it
    // and its module; results of an older revision are not drawn.
    #[test]
    fn a_missing_attribute_is_listed_and_opens_its_card() {
        let mut workspace = corpus_workspace("broken/missing_type2/rtplan.dcm");
        let id = FileId(0);
        let mut state = TagTableState::new();
        state.show(&workspace, Some(id));
        let listed = |state: &TagTableState| -> Vec<TagTableRow> { state.model.iter().collect() };
        assert!(listed(&state).iter().all(|row| !row.missing));

        let results = Rc::new(sigiledit_model::check(
            &workspace,
            &sigiledit_model::CheckOptions::default(),
        ));
        state.set_results(&workspace, Some(results));
        let rows = listed(&state);
        let at = rows
            .iter()
            .position(|row| row.missing)
            .expect("a missing row");
        let row = &rows[at];
        assert_eq!(row.tag, "(0008,0090)");
        assert_eq!(row.value, "(missing)");
        assert_eq!(row.value_kind, TagValueKind::Empty);
        assert_eq!(row.issue_label, "Missing");
        assert!(row.issue_tooltip.contains("Referring Physician's Name"));
        assert!(!row.can_edit && !row.can_delete);
        assert!(rows[at - 1].tag < row.tag && rows[at + 1].tag > row.tag);

        // A click selects it and opens its card.
        state.click(&workspace, at, true);
        let card = state.card().expect("a card");
        assert_eq!(card.name, "Referring Physician's Name");
        assert_eq!(card.in_this_file(), "Missing");
        let line = &card.compliance_lines()[0];
        assert!(line.contains("General Study Module"), "{line}");
        assert!(!state.start_edit(&workspace), "a missing row has no editor");
        // A Type 2 attribute: its Fix adds it empty. One file raises it, so
        // "Fix all of this kind" is not offered.
        let fixes = state.card_fixes();
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].entry, 0);
        assert_eq!(fixes[0].fix, sigiledit_model::Fix::AddEmpty);
        assert_eq!(fixes[0].all, None);

        // Another element's card names no issue.
        let name = listed(&state)
            .iter()
            .position(|row| row.tag == "(0010,0010)")
            .unwrap();
        state.click(&workspace, name, true);
        assert!(state.settle_card(&workspace), "the card above closes");
        assert_eq!(
            state.card().unwrap().compliance_lines(),
            ["No issues under DICOM 2026c"]
        );
        assert!(state.card_fixes().is_empty());

        // Once the workspace changes, the old results are not drawn.
        workspace
            .apply(
                sigiledit_model::CommandKind::SetValue,
                vec![sigiledit_model::Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(0x0010_0010),
                    "OTHER^NAME",
                )],
                sigiledit_model::Source::User,
            )
            .unwrap();
        state.refresh(&workspace);
        assert!(
            listed(&state)
                .iter()
                .all(|row| !row.missing && row.issue_label.is_empty())
        );
        assert_eq!(
            state.card().unwrap().compliance_lines(),
            ["Not checked yet"]
        );
    }

    // @req-13.2 @unit: a closed sequence and a closed item carry the
    // number of warnings below them and what their marker says; open, they
    // carry none, and closed again, the count is back.
    #[test]
    fn a_closed_sequence_carries_the_warnings_inside() {
        // The plan alone: its references to the structure set are broken.
        let workspace = corpus_workspace("broken/unresolved_reference/rtplan.dcm");
        let id = FileId(0);
        let mut state = TagTableState::new();
        state.show(&workspace, Some(id));
        let listed = |state: &TagTableState| -> Vec<TagTableRow> { state.model.iter().collect() };
        let at = |state: &TagTableState, tag: &str| {
            listed(state).iter().position(|row| row.tag == tag).unwrap()
        };
        // Not checked yet: no marker.
        assert!(listed(&state).iter().all(|row| row.inside_count == 0));

        let results = Rc::new(sigiledit_model::check(
            &workspace,
            &sigiledit_model::CheckOptions::default(),
        ));
        state.set_results(&workspace, Some(results.clone()));
        let structure_set = at(&state, "(300C,0060)");
        let row = &listed(&state)[structure_set];
        let path = sigiledit_model::NodePath::top(
            sigiledit_model::Part::Body,
            workspace
                .get(id)
                .unwrap()
                .file
                .body
                .elements
                .iter()
                .position(|e| e.tag == 0x300C_0060)
                .unwrap(),
            0x300C_0060,
        );
        let expected = results.findings_inside(id, &path);
        assert!(expected >= 1, "a broken reference inside");
        assert!(!row.open && row.has_caret);
        assert_eq!(row.inside_count as usize, expected);
        assert_eq!(row.inside_label, inside_label(expected));
        assert!(row.issue_label.is_empty(), "its own warnings are its own");
        // Elements never carry one.
        assert!(
            listed(&state)
                .iter()
                .filter(|row| row.kind == UiRowKind::Element)
                .all(|row| row.inside_count == 0 && row.inside_label.is_empty())
        );

        // Open, the sequence has none; its closed item has them.
        state.toggle(&workspace, structure_set);
        let rows = listed(&state);
        assert_eq!(rows[structure_set].inside_count, 0);
        assert!(rows[structure_set].inside_label.is_empty());
        let item = &rows[structure_set + 1];
        assert_eq!(item.kind, UiRowKind::Item);
        assert!(!item.open);
        assert_eq!(item.inside_count as usize, expected);

        // The item open too: the broken reference shows on its own row.
        state.toggle(&workspace, structure_set + 1);
        let rows = listed(&state);
        assert!(rows.iter().all(|row| row.inside_count == 0));
        assert!(
            rows.iter()
                .any(|row| row.tag == "(0008,1155)" && row.issue_label == "Broken reference")
        );

        // Closed again, the marker is back.
        state.toggle(&workspace, structure_set);
        assert_eq!(
            listed(&state)[structure_set].inside_count as usize,
            expected
        );
    }

    // @req-13.2 @req-3.3 @unit: the *Search tags* filter lists a matching
    // sequence closed and without its items; it still carries the warnings
    // inside.
    #[test]
    fn a_filtered_closed_sequence_carries_the_warnings_inside() {
        let workspace = corpus_workspace("broken/unresolved_reference/rtplan.dcm");
        let id = FileId(0);
        let mut state = TagTableState::new();
        state.show(&workspace, Some(id));
        let results = Rc::new(sigiledit_model::check(
            &workspace,
            &sigiledit_model::CheckOptions::default(),
        ));
        state.set_results(&workspace, Some(results));
        let unfiltered: Vec<TagTableRow> = state.model.iter().collect();
        let count = unfiltered
            .iter()
            .find(|row| row.tag == "(300C,0060)")
            .unwrap()
            .inside_count;
        assert!(count >= 1);

        assert!(state.set_filter(&workspace, "300C,0060"));
        let rows: Vec<TagTableRow> = state.model.iter().collect();
        assert_eq!(rows.len(), 1, "the sequence alone, closed");
        assert!(!rows[0].open);
        assert_eq!(rows[0].inside_count, count);
        assert_eq!(rows[0].inside_label, inside_label(count as usize));
    }

    #[test]
    fn the_marker_says_how_many_warnings_are_inside() {
        assert_eq!(inside_label(0), "");
        assert_eq!(inside_label(1), "1 warning inside");
        assert_eq!(inside_label(3), "3 warnings inside");
    }

    // @req-13.2 @unit: the card of a missing Type 2 attribute draws its
    // *Add empty* button, outlined as a fix; pressing it adds the attribute
    // to pending changes, and the row is the element's, still with its card.
    #[test]
    fn the_card_s_fix_button_adds_the_attribute() {
        let corpus = test_corpus::generate(DEFAULT_SEED);
        let plan = corpus
            .files
            .into_iter()
            .filter(|f| f.name == "broken/missing_type2/rtplan.dcm")
            .collect();
        let dir = SessionDir::with_files("card-fix", plan);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        let index = window
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible.starts_with("rtplan.dcm"))
            .expect("the plan's row")
            .index;
        window.invoke_tree_row_clicked(index);
        slint::platform::update_timers_and_animations();
        let label = "(0008,0090) Referring Physician's Name";
        click_row(window, label);
        assert!(rows(window).iter().any(|r| r.missing && r.selected));
        let button = reveal(window, "Fix: Add empty");
        assert!(!exists(window, "Fix all of this kind: Add empty in 1 file"));
        assert_eq!(button.accessible_role(), Some(AccessibleRole::Button));
        button.invoke_accessible_default_action();
        slint::platform::update_timers_and_animations();
        assert_eq!(session.workspace().pending().len(), 1);
        let row = rows(window)
            .into_iter()
            .find(|r| r.tag == "(0008,0090)")
            .unwrap();
        assert!(!row.missing && row.pending && row.selected);
        assert_eq!(window.get_tag_card().name, "Referring Physician's Name");
        assert_eq!(window.get_tag_card().fixes.row_count(), 0);
    }

    // @req-4.2: an item added, removed or moved moves what is open and the
    // selection with the items; a removed item's selection goes to its
    // sequence.
    #[test]
    fn an_item_change_keeps_what_is_open_and_selected_on_the_same_items() {
        let dir = SessionDir::new("item-changed");
        let mut workspace = sigiledit_model::Workspace::new();
        workspace.open(&[dir.path("patient")], &sigiledit_model::StdFs);
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap()
            .id;
        let mut table = TagTableState::new();
        table.show(&workspace, Some(plan));
        table.expand_all(&workspace);
        let file = &workspace.get(plan).unwrap().file;
        let index = file
            .body
            .elements
            .iter()
            .position(|e| e.tag == 0x300A_00B0)
            .unwrap();
        let beams = NodePath::top(Part::Body, index, 0x300A_00B0);
        let second = beams.item_at(1).unwrap();
        table.reveal(&workspace, &second);
        let open_before = table.expansions[&plan].open_count();

        // An item added before it: it moves on, and stays open.
        table.item_changed(plan, &beams, ItemShift::Inserted(0));
        let third = beams.item_at(2).unwrap();
        assert_eq!(table.selected(), Some(&third));
        assert!(table.expansions[&plan].is_open(&third));
        assert!(!table.expansions[&plan].is_open(&beams.item_at(0).unwrap()));
        assert_eq!(table.expansions[&plan].open_count(), open_before);
        // Moved to the top.
        table.item_changed(plan, &beams, ItemShift::Moved { from: 2, to: 0 });
        assert_eq!(table.selected(), Some(&beams.item_at(0).unwrap()));
        // Removed: the sequence is selected.
        table.item_changed(plan, &beams, ItemShift::Removed(0));
        assert_eq!(table.selected(), Some(&beams));
        assert!(table.expansions[&plan].open_count() < open_before);
        // Another file's change changes nothing shown.
        table.item_changed(FileId(999), &beams, ItemShift::Inserted(0));
        assert_eq!(table.selected(), Some(&beams));
    }

    /// Lets the double-click interval pass, so a card left on screen by a
    /// click on a row below it closes.
    fn settle() {
        i_slint_backend_testing::mock_elapsed_time(
            crate::session::CARD_CLOSE_DELAY + std::time::Duration::from_millis(100),
        );
        slint::platform::update_timers_and_animations();
    }

    /// The label of the first row with `tag`: its tag and name.
    fn label_of(window: &AppWindow, tag: &str) -> String {
        let row = row_of(window, tag);
        format!("{} {}", row.tag, row.name)
    }

    /// Double-clicks the Value cell of the row with `tag`, as the mouse
    /// does, and checks that it edits that row's value: its field shows
    /// over it, and nothing else changed.
    fn assert_value_double_click_edits(session: &crate::Session, tag: &str, context: &str) {
        let window = session.window();
        let label = label_of(window, tag);
        let at = value_cell(window, &label);
        double_click_at(window, at);
        assert!(
            session.editing().is_some(),
            "{context}: no edit started, double-clicked at {at:?}, the table at {:?} {:?}",
            find(window, "Tag table").absolute_position(),
            find(window, "Tag table").size()
        );
        let index = usize::try_from(window.get_tag_editing_index())
            .unwrap_or_else(|_| panic!("{context}: no field"));
        assert_eq!(rows(window)[index].tag, tag, "{context}");
        assert!(rows(window)[index].editing, "{context}");
        assert!(exists(window, &format!("Value of {label}")), "{context}");
        assert!(cards(window).is_empty(), "{context}: the card closed");
        assert!(session.workspace().pending().is_empty(), "{context}");
        assert_eq!(window.get_tag_note(), "", "{context}");
        window.invoke_value_cancel();
        settle();
    }

    // Bug 752: a double-click on a Value cell, as the mouse does it, edits
    // the value, with *Auto-open info* on and off, the row's card open or
    // closed, another row's card open above it, at depth, and with the
    // columns resized.
    #[test]
    fn a_double_click_on_a_value_cell_edits_it() {
        let dir = tag_tree_dir("edit-double-click");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        const SOP_INSTANCE: &str = "(0002,0003)";
        const TRANSFER: &str = "(0002,0010)";

        for auto_open in [true, false] {
            window.set_auto_open_info(auto_open);
            let context = |case: &str| format!("auto-open {auto_open}: {case}");

            // Nothing selected, no card.
            assert_value_double_click_edits(&session, SOP_INSTANCE, &context("no card"));

            // The row's own card open.
            let label = label_of(window, SOP_INSTANCE);
            let index = index_of(window, SOP_INSTANCE);
            window.invoke_tag_row_double_clicked(index as i32);
            assert_eq!(cards(window), [index + 1]);
            assert_value_double_click_edits(&session, SOP_INSTANCE, &context("its card open"));

            // Selected, its card closed.
            click_row(window, &label);
            if !cards(window).is_empty() {
                click_row(window, &label);
            }
            assert!(cards(window).is_empty() && rows(window)[index].selected);
            assert_value_double_click_edits(&session, SOP_INSTANCE, &context("its card closed"));

            // Another row's card open above it.
            let above = index_of(window, "(0002,0002)");
            window.invoke_tag_row_double_clicked(above as i32);
            assert_eq!(cards(window), [above + 1]);
            assert_value_double_click_edits(&session, TRANSFER, &context("a card above"));

            // Patient's Name, further down.
            assert_value_double_click_edits(&session, "(0010,0010)", &context("Patient's Name"));
            scroll(window, 10_000.0);
        }

        // With the Tag · Name column wider and Length narrower.
        window.set_auto_open_info(true);
        scroll(window, 10_000.0);
        drag_border(window, "Resize the Tag · Name column", 60.0);
        drag_border(window, "Resize the Length column", -20.0);
        assert_value_double_click_edits(&session, SOP_INSTANCE, "columns resized");
        drag_border(window, "Resize the Tag · Name column", -100.0);
        assert_value_double_click_edits(&session, TRANSFER, "Tag · Name narrower");
    }

    // Bug 752: at depth 4, with the card of a row above it open.
    #[test]
    fn a_double_click_on_a_value_cell_edits_it_at_depth() {
        let dir = tag_tree_dir("edit-double-click-depth");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        plan_with_gantry(&session);
        let gantry = index_of(window, "(300A,011E)");
        assert_eq!(rows(window)[gantry].depth, 4);
        assert_value_double_click_edits(&session, "(300A,011E)", "depth 4");

        drag_border(window, "Resize the Tag · Name column", 40.0);
        click_row(window, "(300A,0110) Number of Control Points");
        assert_eq!(cards(window).len(), 1);
        assert_value_double_click_edits(&session, "(300A,011E)", "depth 4, a card above");
    }

    // Bug 752: a double-click on the Value cell of a row that cannot be
    // edited in place says why in the status bar, and edits nothing.
    #[test]
    fn a_double_click_on_a_value_that_cannot_be_edited_says_why() {
        let dir = tag_tree_dir("edit-double-click-refused");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        window.invoke_expand_all_sequences();
        slint::platform::update_timers_and_animations();

        // A sequence, and an OB value.
        for (tag, reason) in [
            ("(0029,1010)", "A sequence has no value of its own."),
            ("(0028,2000)", "The value has no text form."),
        ] {
            let label = label_of(window, tag);
            let listed = |window: &AppWindow| {
                rows(window)
                    .iter()
                    .filter(|r| r.kind != UiRowKind::Card)
                    .count()
            };
            let before = listed(window);
            double_click_at(window, value_cell(window, &label));
            assert!(session.editing().is_none(), "{tag}: no edit");
            assert_eq!(window.get_tag_editing_index(), -1, "{tag}");
            let note = window.get_tag_note();
            assert_eq!(note, format!("{label} cannot be edited in place. {reason}"));
            // The two clicks select the row, and open and close its card,
            // as they do anywhere on it: nothing else changes.
            let at = index_of(window, tag);
            assert!(rows(window)[at].selected, "{tag}");
            assert!(cards(window).is_empty(), "{tag}: no card");
            assert_eq!(listed(window), before, "{tag}");
            assert!(session.workspace().pending().is_empty());
            // Only in the Tags view, and until the table changes.
            window.set_main_view(crate::ui::MainView::Find);
            assert!(!exists(window, &note));
            window.set_main_view(crate::ui::MainView::Tags);
            assert!(exists(window, &note));
            click_row(window, &label);
            assert_eq!(window.get_tag_note(), "");
        }
        // An editable row says nothing.
        scroll(window, 10_000.0);
        assert_value_double_click_edits(&session, "(0010,0010)", "an editable row");
    }

    // A double-click elsewhere on a row, as the mouse does it, opens its
    // card, with *Auto-open info* on and off.
    #[test]
    fn a_double_click_elsewhere_on_a_row_opens_its_card() {
        let dir = tag_tree_dir("card-double-click");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        for auto_open in [true, false] {
            window.set_auto_open_info(auto_open);
            for tag in ["(0002,0003)", "(0002,0010)"] {
                let label = label_of(window, tag);
                double_click_at(window, name_cell(window, &label));
                let at = index_of(window, tag);
                assert_eq!(cards(window), [at + 1], "auto-open {auto_open}: {tag}");
                assert!(rows(window)[at].selected);
                assert!(session.editing().is_none());
                settle();
                assert_eq!(cards(window), [at + 1], "auto-open {auto_open}: {tag}");
            }
            window.invoke_tag_row_clicked(index_of(window, "(0002,0010)") as i32);
        }
    }

    // Bug 709: with *Auto-open info* off and a row's card open, a
    // double-click on a row below it opens the card on that row.
    #[test]
    fn a_double_click_below_an_open_card_opens_the_card_on_that_row() {
        let dir = tag_tree_dir("card-double-click-below");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        window.set_auto_open_info(false);
        let a = index_of(window, "(0002,0002)");
        window.invoke_tag_row_double_clicked(a as i32);
        assert_eq!(cards(window), [a + 1]);
        assert_eq!(window.get_tag_card().name, "Media Storage SOP Class UID");

        let b = label_of(window, "(0002,0010)");
        double_click_at(window, name_cell(window, &b));
        let at = index_of(window, "(0002,0010)");
        assert_eq!(cards(window), [at + 1], "one card, right after the row");
        let all = rows(window);
        assert!(all[at].selected);
        assert_eq!(all.iter().filter(|r| r.selected).count(), 1);
        assert_eq!(window.get_tag_card().name, "Transfer Syntax UID");
        settle();
        assert_eq!(cards(window), [at + 1]);
    }

    // Bug 709: a single click on a row below an open card selects it at
    // once, and the card closes once the double-click interval has passed.
    #[test]
    fn a_click_below_an_open_card_closes_it_after_the_double_click_interval() {
        let dir = tag_tree_dir("card-click-below");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        select(window, "ct-001.dcm, 1 of 3");
        for auto_open in [false, true] {
            window.set_auto_open_info(auto_open);
            let a = index_of(window, "(0002,0002)");
            window.invoke_tag_row_double_clicked(a as i32);
            assert_eq!(cards(window), [a + 1]);

            let b = label_of(window, "(0002,0010)");
            reveal(window, &b).mock_single_click(PointerEventButton::Left);
            // Selected at once, the card above still on screen, so the row
            // has not moved.
            let at = index_of(window, "(0002,0010)");
            let all = rows(window);
            assert!(
                all[at].selected && !all[a].selected,
                "auto-open {auto_open}"
            );
            assert_eq!(cards(window), [a + 1], "auto-open {auto_open}");
            assert_eq!(window.get_tag_card().name, "Media Storage SOP Class UID");

            settle();
            let at = index_of(window, "(0002,0010)");
            assert!(rows(window)[at].selected);
            if auto_open {
                assert_eq!(cards(window), [at + 1], "auto-open opens its own");
                assert_eq!(window.get_tag_card().name, "Transfer Syntax UID");
            } else {
                assert!(cards(window).is_empty());
                assert_eq!(window.get_tag_card().name, "");
            }
            window.invoke_tag_row_clicked(at as i32);
            settle();
        }
    }

    /// A model listing `entries`, each row's value naming its entry.
    fn listed_model(entries: &[Entry]) -> (VecModel<TagTableRow>, Vec<TagTableRow>) {
        let items: Vec<TagTableRow> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| TagTableRow {
                index: index as i32,
                value: format!("{entry:?}").into(),
                ..TagTableRow::default()
            })
            .collect();
        (VecModel::from(items.clone()), items)
    }

    // Bug 752: the model changes in place, so the rows that stay keep
    // their instances: a card moving up is removed and inserted, and the
    // rows between are only told their new index.
    #[test]
    fn the_model_changes_only_what_differs() {
        let row = |element: usize| Entry::Row(NodePath::top(Part::Body, element, element as u32));
        let before = [row(0), row(1), row(2), row(3), Entry::Card, row(4)];
        let after = [row(0), Entry::Card, row(1), row(2), row(3), row(4)];
        assert_eq!(
            matched(&before[1..5], &after[1..5]),
            [
                Step::Insert,
                Step::Keep,
                Step::Keep,
                Step::Keep,
                Step::Remove
            ]
        );

        let (model, _) = listed_model(&before);
        let (_, items) = listed_model(&after);
        let changes = Rc::new(std::cell::RefCell::new(Vec::new()));
        struct Changes(Rc<std::cell::RefCell<Vec<String>>>);
        impl i_slint_core::model::ModelChangeListener for Changes {
            fn row_changed(self: std::pin::Pin<&Self>, row: usize) {
                self.0.borrow_mut().push(format!("changed {row}"));
            }
            fn row_added(self: std::pin::Pin<&Self>, index: usize, count: usize) {
                self.0.borrow_mut().push(format!("added {index} {count}"));
            }
            fn row_removed(self: std::pin::Pin<&Self>, index: usize, count: usize) {
                self.0.borrow_mut().push(format!("removed {index} {count}"));
            }
            fn reset(self: std::pin::Pin<&Self>) {
                self.0.borrow_mut().push("reset".to_owned());
            }
        }
        let tracker = Box::pin(i_slint_core::model::ModelChangeListenerContainer::new(
            Changes(changes.clone()),
        ));
        model
            .model_tracker()
            .attach_peer(tracker.as_ref().model_peer());
        update_in_place(&model, &before, &after, items.clone());
        assert_eq!(model.iter().collect::<Vec<_>>(), items);
        assert_eq!(
            *changes.borrow(),
            [
                "added 1 1",
                "changed 2",
                "changed 3",
                "changed 4",
                "removed 5 1",
            ]
        );

        // Nothing changed: nothing is told.
        changes.borrow_mut().clear();
        update_in_place(&model, &after, &after, items.clone());
        assert!(changes.borrow().is_empty());
    }
}
