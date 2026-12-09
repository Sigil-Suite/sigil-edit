// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A parsed data set as the hand-coded 1C/2C conditions read it
//! ([`AttributeTree`]), and an element's values as text.

use std::collections::HashMap;

use sigiledit_dicom::{ByteOrder, DataSet, Element, Value};
use sigiledit_standard::{Attribute, AttributeTree, SpecificCharacterSet};

use crate::tags::value::{full_text, is_text_vr, numbers};

/// One data set (the body's top level or one item) with the items of each
/// of its sequences, read in the file's character set and byte order.
pub(crate) struct Tree<'a> {
    /// The data set.
    pub(crate) set: &'a DataSet,
    charset: &'a SpecificCharacterSet,
    order: ByteOrder,
    /// The items of the first sequence with each tag, in order.
    pub(crate) items: HashMap<u32, Vec<Tree<'a>>>,
}

impl<'a> Tree<'a> {
    /// `set` and every item below it.
    pub(crate) fn new(
        set: &'a DataSet,
        charset: &'a SpecificCharacterSet,
        order: ByteOrder,
    ) -> Self {
        let mut items = HashMap::new();
        for element in &set.elements {
            let Value::Sequence(sequence) = &element.value else {
                continue;
            };
            items.entry(element.tag).or_insert_with(|| {
                sequence
                    .items
                    .iter()
                    .map(|item| Tree::new(&item.data_set, charset, order))
                    .collect()
            });
        }
        Tree {
            set,
            charset,
            order,
            items,
        }
    }
}

impl AttributeTree for Tree<'_> {
    fn attribute(&self, tag: u32) -> Option<Attribute<'_>> {
        let element = self.set.get(tag)?;
        Some(match &element.value {
            Value::Sequence(_) => Attribute::Items(
                self.items
                    .get(&tag)
                    .map(|items| items.iter().map(|t| t as &dyn AttributeTree).collect())
                    .unwrap_or_default(),
            ),
            _ => Attribute::Values(values(element, self.charset, self.order)),
        })
    }
}

/// The value of `element` as text, `\` between values: a text value
/// decoded in `charset` with each value's padding trimmed, binary numbers
/// in `order`, AT as `(GGGG,EEEE)`. `None` for a VR with no text form, a
/// sequence, a value not loaded or encapsulated, and binary numbers whose
/// length is not a whole number of values.
pub(crate) fn element_text(
    element: &Element,
    charset: &SpecificCharacterSet,
    order: ByteOrder,
) -> Option<String> {
    let vr = element.vr.as_str()?;
    let Value::Bytes(bytes) = &element.value else {
        return None;
    };
    if is_text_vr(vr) {
        Some(full_text(vr, bytes, charset))
    } else {
        numbers(vr, bytes, order)
    }
}

/// The values of `element`, one entry each, without padding; empty for an
/// element with no value or no text form.
pub(crate) fn values(
    element: &Element,
    charset: &SpecificCharacterSet,
    order: ByteOrder,
) -> Vec<String> {
    let Some(text) = element_text(element, charset, order) else {
        return Vec::new();
    };
    split(element.vr.as_str().unwrap_or("UN"), &text)
}

/// `text` of `vr` split into its values: at `\` where the VR takes several,
/// as one value otherwise; none for empty text.
pub(crate) fn split(vr: &str, text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let multi = sigiledit_standard::vr::rule(vr).is_none_or(|rule| rule.multi_valued);
    if multi {
        text.split('\\')
            .map(|value| value.trim_matches(|c| c == '\0' || c == ' ').to_owned())
            .collect()
    } else {
        vec![text.to_owned()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::{file, text};
    use sigiledit_standard::condition::evaluate;
    use sigiledit_standard::schema::Expr;

    #[test]
    fn values_are_read_as_conditions_read_them() {
        let file = file();
        let charset = SpecificCharacterSet::default();
        let tree = Tree::new(&file.body, &charset, ByteOrder::Little);
        // Patient's Name, a value; the beams, two items.
        let Some(Attribute::Values(name)) = tree.attribute(0x0010_0010) else {
            panic!("a value");
        };
        assert_eq!(name, ["A^B"]);
        let Some(Attribute::Items(beams)) = tree.attribute(0x300A_00B0) else {
            panic!("items");
        };
        assert_eq!(beams.len(), 2);
        assert!(tree.attribute(0x0008_0060).is_none());
        // A condition reads the tree.
        let present = Expr::Present {
            path: vec!["/".to_owned(), "(300A,00B0)".to_owned()],
        };
        assert!(evaluate(&present, &[&tree]));
    }

    #[test]
    fn at_values_are_written_in_upper_case_with_parentheses() {
        let at = text(
            0x0020_9165,
            b"AT",
            &[0x54, 0x00, 0x20, 0x00, 0x0A, 0x30, 0xB0, 0x00],
        );
        let values = values(&at, &SpecificCharacterSet::default(), ByteOrder::Little);
        assert_eq!(values, ["(0054,0020)", "(300A,00B0)"]);
        // Several text values, padding trimmed; one value for a VR that
        // takes one.
        let cs = text(0x0008_0008, b"CS", b"ORIGINAL\\PRIMARY ");
        assert_eq!(
            super::values(&cs, &SpecificCharacterSet::default(), ByteOrder::Little),
            ["ORIGINAL", "PRIMARY"]
        );
        assert_eq!(split("LT", "a\\b"), ["a\\b"]);
        assert!(split("CS", "").is_empty());
    }
}
