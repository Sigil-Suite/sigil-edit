// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A data set read from JSON, which the unit tests of the condition and
//! profile rules evaluate their fixtures on.

use std::collections::HashMap;

use serde_json::Value;

use crate::condition::{Attribute, AttributeTree};
use crate::tag::TagPattern;

/// A data set or item read from JSON: an object from a tag, such as
/// `"(300A,00B0)"`, to an array of strings (values) or of objects
/// (items). An empty array is an attribute with no value.
#[derive(Debug, Default)]
pub(crate) struct Tree {
    values: HashMap<u32, Vec<String>>,
    items: HashMap<u32, Vec<Tree>>,
}

impl Tree {
    pub(crate) fn from_json(json: &Value) -> Result<Self, String> {
        let object = json
            .as_object()
            .ok_or_else(|| format!("{json} is not an object"))?;
        let mut tree = Tree::default();
        for (tag, list) in object {
            let value = TagPattern::parse(tag)
                .filter(TagPattern::is_exact)
                .ok_or_else(|| format!("{tag} is not a tag"))?
                .value;
            let list = list
                .as_array()
                .ok_or_else(|| format!("{tag}: not an array"))?;
            if !list.is_empty() && list.iter().all(Value::is_object) {
                let items = list.iter().map(Tree::from_json).collect::<Result<_, _>>()?;
                tree.items.insert(value, items);
            } else {
                let values = list
                    .iter()
                    .map(|v| v.as_str().map(str::to_owned))
                    .collect::<Option<_>>()
                    .ok_or_else(|| format!("{tag}: values are not all strings"))?;
                tree.values.insert(value, values);
            }
        }
        Ok(tree)
    }

    /// The item reached from this data set by `at`: each step a sequence
    /// and an item index.
    pub(crate) fn walk(&self, at: &[(u32, usize)]) -> Option<Vec<&dyn AttributeTree>> {
        let mut scope: Vec<&dyn AttributeTree> = vec![self];
        let mut tree = self;
        for &(tag, index) in at {
            tree = tree.items.get(&tag)?.get(index)?;
            scope.push(tree);
        }
        Some(scope)
    }
}

impl AttributeTree for Tree {
    fn attribute(&self, tag: u32) -> Option<Attribute<'_>> {
        if let Some(values) = self.values.get(&tag) {
            return Some(Attribute::Values(values.clone()));
        }
        self.items
            .get(&tag)
            .map(|items| Attribute::Items(items.iter().map(|t| t as _).collect()))
    }
}
