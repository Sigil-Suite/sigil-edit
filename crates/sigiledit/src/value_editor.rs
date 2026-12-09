// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A value being edited in place in the tag table (requirements 4.1 and
//! 8.4; Editing page, *Editing a value in place*).
//!
//! A [`ValueEditor`] holds the element being edited, as the model's
//! [`EditTarget`] gives it, and the text typed so far, checked on each
//! keystroke: while the value can be stored, the hint under the field gives
//! the VR, its limit and the count; while it cannot, the reason. Enter
//! stages a value that can be stored, as an [`Edit`] the session applies;
//! a blocked one stays in the field, and nothing is staged. *Write invalid
//! value anyway…* stages a blocked value exactly as typed, recording the
//! override, where the model allows it.
//!
//! A value the file's character set cannot hold (8.5) is blocked with no
//! override; its block offers *Switch file to UTF-8 (ISO_IR 192)…*
//! ([`ValueEditor::offers_switch`]). Once the file is switched, the session
//! points the editor at the element again ([`ValueEditor::retarget`]), and
//! the same text is checked in UTF-8.
//!
//! An element whose edit carries a warning, (0002,0010) Transfer Syntax
//! UID (8.6), shows the warning in place of the hint while its value can be
//! stored ([`ValueEditor::warning`]). Enter, with the warning in view, is
//! the confirmation, and stages the edit as any other.
//!
//! The editor builds no bytes itself: [`EditTarget::stage`] does (12.2).

use sigiledit_model::validate::{Blocked, Validity};
use sigiledit_model::{Edit, EditTarget, NodePath, StageError};

/// What Enter in the field does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnterOutcome {
    /// The text is the value as it was: the edit ends, and nothing is
    /// staged.
    Unchanged,
    /// The value cannot be stored: nothing is staged, and the reason stays
    /// under the field.
    Blocked,
    /// Stage this edit.
    Stage(Edit),
}

/// One value being edited.
#[derive(Clone, Debug)]
pub struct ValueEditor {
    target: EditTarget,
    node: NodePath,
    text: String,
    validity: Validity,
    /// Why a value that passes its VR and VM still cannot be stored: its
    /// file's character set cannot hold a character, or the file refused
    /// it. No override is offered.
    refused: Option<String>,
}

impl ValueEditor {
    /// Starts editing the element `target` names, at row `node`, from its
    /// value as it is.
    pub fn start(target: EditTarget, node: NodePath) -> Self {
        let text = target.text.clone();
        let mut editor = ValueEditor {
            validity: target.check(&text),
            target,
            node,
            text: String::new(),
            refused: None,
        };
        editor.edited(text);
        editor
    }

    /// The field now holds `text`: checks it again.
    pub fn edited(&mut self, text: String) {
        self.validity = self.target.check(&text);
        self.refused = match self.target.stage(&text, false) {
            Err(StageError::Encode(failure)) => Some(StageError::Encode(failure).reason()),
            _ => None,
        };
        self.text = text;
    }

    /// Points the edit at `target`, at row `node`, keeping the text typed and
    /// checking it again: after the file changed under the edit, as when it
    /// was switched to UTF-8 or an element was added above the row.
    pub fn retarget(&mut self, target: EditTarget, node: NodePath) {
        self.target = target;
        self.node = node;
        let text = std::mem::take(&mut self.text);
        self.edited(text);
    }

    /// Whether the block offers *Switch file to UTF-8 (ISO_IR 192)…*: the
    /// file's character set cannot hold the value, in the body (8.5).
    pub fn offers_switch(&self) -> bool {
        self.refused.is_none() && self.target.offers_switch(&self.text)
    }

    /// The file refused the staged value, for `reason`: it shows as the
    /// value's block, with no override, until the text changes.
    pub fn refuse(&mut self, reason: String) {
        self.refused = Some(reason);
    }

    /// Enter in the field.
    pub fn enter(&self) -> EnterOutcome {
        if self.text == self.target.text {
            return EnterOutcome::Unchanged;
        }
        if self.is_blocked() {
            return EnterOutcome::Blocked;
        }
        match self.target.stage(&self.text, false) {
            Ok(edit) => EnterOutcome::Stage(edit),
            Err(_) => EnterOutcome::Blocked,
        }
    }

    /// *Write invalid value*, confirmed: the edit that stores the blocked
    /// value exactly as typed, recording the override. `None` unless the
    /// value is blocked and its block can be overridden.
    pub fn force(&self) -> Option<Edit> {
        if !self.can_override() {
            return None;
        }
        self.target.stage(&self.text, true).ok()
    }

    /// The row being edited.
    pub fn node(&self) -> &NodePath {
        &self.node
    }

    /// The element being edited.
    pub fn target(&self) -> &EditTarget {
        &self.target
    }

    /// The text in the field.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the value cannot be stored as it is.
    pub fn is_blocked(&self) -> bool {
        self.refused.is_some() || !self.validity.is_valid()
    }

    /// The block, when the value breaks its VR or VM.
    fn blocked(&self) -> Option<&Blocked> {
        match &self.validity {
            Validity::Blocked(blocked) => Some(blocked),
            Validity::Valid(_) => None,
        }
    }

    /// Whether *Write invalid value anyway…* is offered: the value breaks
    /// its VR or VM, and has bytes to store exactly as typed.
    pub fn can_override(&self) -> bool {
        self.refused.is_none() && self.blocked().is_some_and(|blocked| blocked.overridable)
    }

    /// The warning the element's edit carries, while the value can be
    /// stored: for (0002,0010) Transfer Syntax UID, that only the label
    /// changes (8.6). A value that cannot be stored shows its reason
    /// instead, since it cannot be committed.
    pub fn warning(&self) -> Option<&'static str> {
        if self.is_blocked() {
            return None;
        }
        self.target.warning()
    }

    /// The line under the field: the warning or else the hint while the
    /// value can be stored, and otherwise the reason it cannot.
    pub fn message(&self) -> String {
        if let Some(reason) = &self.refused {
            return reason.clone();
        }
        match &self.validity {
            Validity::Valid(hint) => self.warning().map_or_else(|| hint.text(), str::to_owned),
            Validity::Blocked(blocked) => blocked.reason.clone(),
        }
    }

    /// The body of the override's confirmation, naming the value and the
    /// VR: `"abc" breaks the DS rules. It will be stored exactly as typed…`.
    pub fn override_text(&self) -> String {
        const AFTER: &str = "It will be stored exactly as typed, shown in red in the tree, and \
                             recorded in the change log. Other software may reject the file. Use \
                             this only to build test data.";
        let vr = &self.target.vr;
        let value = &self.text;
        let lead = match self.blocked() {
            Some(Blocked {
                breaks_vr: false,
                count: Some((count, wanted)),
                ..
            }) => {
                let values = if *count == 1 { "value" } else { "values" };
                let verb = match wanted.parse::<usize>() {
                    Ok(1) => "is required",
                    Ok(_) => "are required",
                    Err(_) => "are allowed",
                };
                format!("\"{value}\" has {count} {values} where {wanted} {verb}.")
            }
            _ => format!("\"{value}\" breaks the {vr} rules."),
        };
        format!("{lead} {AFTER}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_dicom::ByteOrder;
    use sigiledit_model::{ElementPath, FileId, Part, TRANSFER_SYNTAX_WARNING};
    use sigiledit_standard::SpecificCharacterSet;

    fn target(vr: &str, vm: &str, text: &str) -> EditTarget {
        EditTarget {
            file: FileId(0),
            path: ElementPath::top(0x300A_012C),
            vr: vr.to_owned(),
            vm: vm.to_owned(),
            name: "Isocenter Position".to_owned(),
            charset: SpecificCharacterSet::parse("ISO_IR 100").unwrap(),
            order: ByteOrder::Little,
            text: text.to_owned(),
        }
    }

    fn editor(vr: &str, vm: &str, text: &str) -> ValueEditor {
        ValueEditor::start(
            target(vr, vm, text),
            NodePath::top(Part::Body, 4, 0x300A_012C),
        )
    }

    #[test]
    fn an_edit_starts_from_the_value_with_its_hint() {
        let editor = editor("SH", "1", "fourteen chars");
        assert_eq!(editor.text(), "fourteen chars");
        assert!(!editor.is_blocked());
        assert_eq!(
            editor.message(),
            "SH · up to 16 characters · 14/16 · Enter to stage, Esc to cancel"
        );
        assert_eq!(editor.node(), &NodePath::top(Part::Body, 4, 0x300A_012C));
    }

    #[test]
    fn enter_on_the_value_as_it_was_stages_nothing() {
        let mut editor = editor("DS", "3", "0\\0\\0");
        assert_eq!(editor.enter(), EnterOutcome::Unchanged);
        editor.edited("1\\0\\0".to_owned());
        editor.edited("0\\0\\0".to_owned());
        assert_eq!(editor.enter(), EnterOutcome::Unchanged);
    }

    // @req-8.4: Enter does not stage a value that cannot be stored.
    #[test]
    fn enter_on_a_blocked_value_stages_nothing_and_keeps_the_reason() {
        let mut editor = editor("DS", "3", "0\\0\\0");
        editor.edited("0.0\\-12.5\\4,0".to_owned());
        assert!(editor.is_blocked());
        assert_eq!(editor.enter(), EnterOutcome::Blocked);
        assert!(
            editor
                .message()
                .contains("value 3 of 3, \"4,0\", is not a decimal string")
        );
        assert!(editor.can_override());
        editor.edited("0.0\\-12.5".to_owned());
        assert_eq!(editor.message(), "3 values are required; this has 2.");
        assert_eq!(editor.enter(), EnterOutcome::Blocked);
    }

    #[test]
    fn enter_on_a_valid_change_stages_it() {
        let mut editor = editor("DS", "3", "0\\0\\0");
        editor.edited("0.0\\-12.5\\4.0".to_owned());
        assert_eq!(
            editor.enter(),
            EnterOutcome::Stage(Edit::SetValue {
                file: FileId(0),
                path: ElementPath::top(0x300A_012C),
                value: b"0.0\\-12.5\\4.0".to_vec(),
                overridden: false,
            })
        );
        assert_eq!(editor.force(), None, "a valid value is not forced");
    }

    // @req-8.4: the override stores the value exactly as typed.
    #[test]
    fn force_writes_a_blocked_value_as_typed_only_where_it_can() {
        let mut editor = editor("DS", "1", "2");
        editor.edited("abc".to_owned());
        assert_eq!(
            editor.force(),
            Some(Edit::SetValue {
                file: FileId(0),
                path: ElementPath::top(0x300A_012C),
                value: b"abc".to_vec(),
                overridden: true,
            })
        );
        // Text that is not a number has no bytes in US.
        let mut us = ValueEditor::start(
            target("US", "1", "1"),
            NodePath::top(Part::Body, 0, 0x0028_0010),
        );
        us.edited("abc".to_owned());
        assert!(us.is_blocked() && !us.can_override());
        assert_eq!(us.force(), None);
    }

    // @req-8.5: blocked with no override, and the switch offered.
    #[test]
    fn a_character_the_file_cannot_hold_is_blocked_with_the_switch_and_no_override() {
        let mut editor = ValueEditor::start(
            target("PN", "1", "A^B"),
            NodePath::top(Part::Body, 1, 0x0010_0010),
        );
        assert!(!editor.offers_switch());
        editor.edited("李^华".to_owned());
        assert!(editor.is_blocked());
        assert!(!editor.can_override());
        assert!(editor.offers_switch());
        assert_eq!(editor.enter(), EnterOutcome::Blocked);
        assert_eq!(editor.force(), None);
        assert_eq!(
            editor.message(),
            "This file's character set is ISO_IR 100 (Latin-1), which can't store 李 or 华."
        );
        editor.edited("LI^HUA".to_owned());
        assert!(!editor.is_blocked());
        assert!(!editor.offers_switch());
        // A block for another reason offers no switch.
        editor.edited("A".repeat(70));
        assert!(editor.is_blocked() && !editor.offers_switch());
    }

    // @req-8.5: after the switch, the same text can be committed.
    #[test]
    fn retargeted_at_a_utf8_file_the_same_text_can_be_staged() {
        let mut editor = ValueEditor::start(
            target("PN", "1", "A^B"),
            NodePath::top(Part::Body, 1, 0x0010_0010),
        );
        editor.edited("山田^太郎".to_owned());
        assert!(editor.is_blocked());
        let utf8 = EditTarget {
            charset: SpecificCharacterSet::parse("ISO_IR 192").unwrap(),
            ..target("PN", "1", "A^B")
        };
        let moved = NodePath::top(Part::Body, 2, 0x0010_0010);
        editor.retarget(utf8, moved.clone());
        assert_eq!(editor.text(), "山田^太郎");
        assert_eq!(editor.node(), &moved);
        assert!(!editor.is_blocked() && !editor.offers_switch());
        assert_eq!(
            editor.enter(),
            EnterOutcome::Stage(Edit::SetValue {
                file: FileId(0),
                path: ElementPath::top(0x300A_012C),
                value: "山田^太郎".as_bytes().to_vec(),
                overridden: false,
            })
        );
    }

    #[test]
    fn a_refusal_from_the_file_blocks_until_the_text_changes() {
        let mut editor = editor("SH", "1", "A");
        editor.edited("B".to_owned());
        editor.refuse("The value is too long for the element's encoding".to_owned());
        assert!(editor.is_blocked() && !editor.can_override());
        assert_eq!(editor.enter(), EnterOutcome::Blocked);
        editor.edited("C".to_owned());
        assert!(!editor.is_blocked());
    }

    // @req-8.6 @unit: the Transfer Syntax UID edit shows its warning, and
    // Enter stages it.
    #[test]
    fn a_transfer_syntax_edit_shows_the_warning() {
        let transfer_syntax = EditTarget {
            path: ElementPath::top(0x0002_0010),
            name: "Transfer Syntax UID".to_owned(),
            ..target("UI", "1", "1.2.840.10008.1.2.1")
        };
        let mut editor =
            ValueEditor::start(transfer_syntax, NodePath::top(Part::Meta, 3, 0x0002_0010));
        assert_eq!(editor.warning(), Some(TRANSFER_SYNTAX_WARNING));
        assert_eq!(editor.message(), TRANSFER_SYNTAX_WARNING);
        editor.edited("1.2.840.10008.1.2".to_owned());
        assert_eq!(editor.message(), TRANSFER_SYNTAX_WARNING);
        assert_eq!(
            editor.enter(),
            EnterOutcome::Stage(Edit::SetValue {
                file: FileId(0),
                path: ElementPath::top(0x0002_0010),
                value: b"1.2.840.10008.1.2".to_vec(),
                overridden: false,
            })
        );
        // A malformed UID shows its block instead.
        editor.edited("1.2.abc".to_owned());
        assert!(editor.is_blocked());
        assert_eq!(editor.warning(), None);
        assert_ne!(editor.message(), TRANSFER_SYNTAX_WARNING);
        assert_eq!(editor.enter(), EnterOutcome::Blocked);
        // Any other element has no warning.
        assert_eq!(self::editor("SH", "1", "A").warning(), None);
    }

    #[test]
    fn the_confirmation_names_the_value_and_the_vr() {
        let mut editor = editor("DS", "3", "0\\0\\0");
        editor.edited("0.0\\-12.5\\4,0".to_owned());
        assert_eq!(
            editor.override_text(),
            "\"0.0\\-12.5\\4,0\" breaks the DS rules. It will be stored exactly as typed, \
             shown in red in the tree, and recorded in the change log. Other software may \
             reject the file. Use this only to build test data."
        );
        editor.edited("0.0\\-12.5".to_owned());
        assert!(
            editor
                .override_text()
                .starts_with("\"0.0\\-12.5\" has 2 values where 3 are required. It will be")
        );
        let mut one = self::editor("CS", "1", "A");
        one.edited("A\\B".to_owned());
        assert!(
            one.override_text()
                .starts_with("\"A\\B\" has 2 values where 1 is required.")
        );
    }
}
