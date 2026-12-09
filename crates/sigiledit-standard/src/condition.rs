// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The hand-coded conditions of 1C and 2C attributes (requirement 8.7),
//! evaluated against a data set.
//!
//! Each rule of `rules/conditions.json` ([`crate::condition_rules`]) codes
//! the condition of one attribute row of a PS3.3 module or macro table as
//! an [`Expr`], or is marked not checkable with the reason. A rule is
//! evaluated on an [`AttributeTree`], which a parsed data set implements:
//! this crate does not parse files.

use crate::schema::{Anchor, Compare, ConditionRule, ConditionStatus, Expr, parse_path};

/// The attributes of a data set or of one sequence item, as a condition
/// reads them.
pub trait AttributeTree {
    /// The attribute `tag` (group in the high 16 bits), or `None` if it is
    /// absent.
    fn attribute(&self, tag: u32) -> Option<Attribute<'_>>;
}

/// What a condition reads of a present attribute.
pub enum Attribute<'a> {
    /// The values of an attribute that is not a sequence, as text, one entry
    /// per value; empty for an attribute with no value.
    ///
    /// An AT value (an attribute tag) must be given as `(gggg,eeee)`, with
    /// the parentheses and the comma and with upper-case hexadecimal digits,
    /// for example `(0054,0020)`: the coded rules compare AT values with
    /// text in that form (`rules/README.md`), so any other form, such as
    /// `gggg,eeee`, `ggggeeee` or lower-case digits, matches no rule.
    Values(Vec<String>),
    /// The items of a sequence; empty for a sequence with none.
    Items(Vec<&'a dyn AttributeTree>),
}

/// Whether `expr` holds where the conditional attribute would be.
///
/// `scope` is the chain of data sets from the top level to the item that
/// holds the conditional attribute: `scope[0]` is the top-level data set,
/// and the last entry is that item (the top-level data set itself for a
/// top-level attribute). An empty scope finds nothing.
///
/// - `present` is true for an attribute that is there, even with no value
///   or no items.
/// - `equals` compares each value with leading spaces and trailing spaces
///   and NULs (padding) removed: as numbers when both sides read as one,
///   otherwise as text. Position 0 matches any value, n only Value n. A
///   sequence equals nothing.
/// - `value_count` counts the values, or the items of a sequence. An absent
///   attribute has 0.
/// - `any_item` is false for an absent sequence and for one with no items.
///   Inside it, paths start from the item tried.
/// - A path whose `..` go above the top-level data set finds nothing.
pub fn evaluate(expr: &Expr, scope: &[&dyn AttributeTree]) -> bool {
    match expr {
        Expr::Present { path } => find(scope, path).is_some_and(|(_, a)| a.is_some()),
        Expr::Equals {
            path,
            value,
            position,
        } => match find(scope, path) {
            Some((_, Some(Attribute::Values(values)))) => {
                let mut candidates = values.iter().enumerate();
                candidates.any(|(index, found)| {
                    (*position == 0 || index + 1 == *position as usize) && same(found, value)
                })
            }
            _ => false,
        },
        Expr::ValueCount {
            path,
            compare,
            count,
        } => {
            let found = match find(scope, path) {
                Some((_, Some(Attribute::Values(values)))) => values.len(),
                Some((_, Some(Attribute::Items(items)))) => items.len(),
                _ => 0,
            };
            let count = *count as usize;
            match compare {
                Compare::AtLeast => found >= count,
                Compare::AtMost => found <= count,
                Compare::Exactly => found == count,
            }
        }
        Expr::AnyItem { path, expr } => match find(scope, path) {
            Some((base, Some(Attribute::Items(items)))) => items.iter().any(|&item| {
                let mut inner: Vec<&dyn AttributeTree> = scope[..=base].to_vec();
                inner.push(item);
                evaluate(expr, &inner)
            }),
            _ => false,
        },
        Expr::And { exprs } => exprs.iter().all(|e| evaluate(e, scope)),
        Expr::Or { exprs } => exprs.iter().any(|e| evaluate(e, scope)),
        Expr::Not { expr } => !evaluate(expr, scope),
    }
}

/// The index in `scope` of the data set `path` starts from, and its
/// attribute there; `None` if the path leaves the scope or is malformed.
fn find<'s>(
    scope: &[&'s dyn AttributeTree],
    path: &[String],
) -> Option<(usize, Option<Attribute<'s>>)> {
    let (anchor, tag) = parse_path(path)?;
    let base = match anchor {
        Anchor::Root => 0,
        Anchor::Up(up) => scope.len().checked_sub(1 + up)?,
    };
    let tree = scope.get(base)?;
    Some((base, tree.attribute(tag)))
}

/// Whether the value `found` in a file is `wanted`, padding aside.
fn same(found: &str, wanted: &str) -> bool {
    let found = found.trim_end_matches([' ', '\0']).trim_start_matches(' ');
    match (found.parse::<f64>(), wanted.parse::<f64>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => found == wanted,
    }
}

impl ConditionRule {
    /// Whether the condition holds where the attribute would be, `scope`
    /// being as for [`evaluate`]; `None` for a rule that is not checkable.
    pub fn holds(&self, scope: &[&dyn AttributeTree]) -> Option<bool> {
        match (self.status, &self.expr) {
            (ConditionStatus::Coded, Some(expr)) => Some(evaluate(expr, scope)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use serde_json::Value;

    use super::*;
    use crate::schema::Source;
    use crate::tag::TagPattern;
    use crate::test_tree::Tree;

    fn tree(json: Value) -> Tree {
        Tree::from_json(&json).unwrap()
    }

    fn path(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    fn present(p: &str) -> Expr {
        Expr::Present { path: path(p) }
    }

    fn equals(p: &str, value: &str, position: u32) -> Expr {
        Expr::Equals {
            path: path(p),
            value: value.into(),
            position,
        }
    }

    fn count(p: &str, compare: Compare, count: u32) -> Expr {
        Expr::ValueCount {
            path: path(p),
            compare,
            count,
        }
    }

    fn any_item(p: &str, expr: Expr) -> Expr {
        Expr::AnyItem {
            path: path(p),
            expr: Box::new(expr),
        }
    }

    fn not(expr: Expr) -> Expr {
        Expr::Not {
            expr: Box::new(expr),
        }
    }

    fn top(expr: &Expr, data: &Tree) -> bool {
        evaluate(expr, &[data])
    }

    #[test]
    fn present_is_true_for_an_attribute_with_or_without_a_value() {
        let data = tree(serde_json::json!({
            "(300A,00B8)": ["MLCX"],
            "(300A,00BE)": [],
            "(300A,00B0)": [{}],
        }));
        assert!(top(&present("(300A,00B8)"), &data));
        assert!(top(&present("(300A,00BE)"), &data), "empty");
        assert!(top(&present("(300A,00B0)"), &data), "a sequence");
        assert!(!top(&present("(300A,00BC)"), &data), "absent");
    }

    #[test]
    fn equals_ignores_padding_and_compares_numbers_as_numbers() {
        let data = tree(serde_json::json!({
            "(300A,000C)": ["PATIENT "],
            "(0008,0100)": [" 130331\0"],
            "(300A,0080)": ["+2.0", "0"],
            "(0008,0060)": ["RTPLAN"],
            "(300A,00B0)": [{}],
        }));
        assert!(top(&equals("(300A,000C)", "PATIENT", 0), &data));
        assert!(top(&equals("(0008,0100)", "130331", 0), &data));
        assert!(top(&equals("(300A,0080)", "2", 0), &data), "numerically");
        assert!(top(&equals("(300A,0080)", "0", 2), &data), "Value 2");
        assert!(!top(&equals("(300A,0080)", "0", 1), &data), "not Value 1");
        assert!(!top(&equals("(300A,0080)", "2", 3), &data), "no Value 3");
        assert!(!top(&equals("(0008,0060)", "rtplan", 0), &data), "case");
        assert!(!top(&equals("(300A,00B0)", "1", 0), &data), "a sequence");
        assert!(!top(&equals("(300A,00B8)", "MLCX", 0), &data), "absent");
    }

    #[test]
    fn value_count_counts_values_or_items_and_zero_when_absent() {
        let data = tree(serde_json::json!({
            "(300A,00BE)": ["-200", "-195", "-190"],
            "(300A,00B6)": [{}, {}],
            "(300A,00E1)": [],
        }));
        assert!(top(&count("(300A,00BE)", Compare::Exactly, 3), &data));
        assert!(top(&count("(300A,00BE)", Compare::AtLeast, 2), &data));
        assert!(!top(&count("(300A,00BE)", Compare::AtMost, 2), &data));
        assert!(top(&count("(300A,00B6)", Compare::Exactly, 2), &data));
        assert!(top(&count("(300A,00E1)", Compare::Exactly, 0), &data));
        assert!(top(&count("(300A,00D0)", Compare::AtMost, 0), &data));
        assert!(!top(&count("(300A,00D0)", Compare::AtLeast, 1), &data));
    }

    #[test]
    fn any_item_tries_each_item_with_paths_from_it() {
        let data = tree(serde_json::json!({
            "(3010,002E)": [
                {"(0008,0100)": ["130330"], "(0008,0102)": ["DCM"]},
                {"(0008,0100)": ["130331"], "(0008,0102)": ["DCM"]},
            ],
            "(300A,00B0)": [{"(300A,0111)": [{"(300A,0112)": ["0"]}]}],
            "(300A,0070)": [],
        }));
        let leaf_pairs = any_item(
            "(3010,002E)",
            Expr::And {
                exprs: vec![
                    equals("(0008,0100)", "130331", 0),
                    equals("(0008,0102)", "DCM", 0),
                ],
            },
        );
        assert!(top(&leaf_pairs, &data));
        let single_leaves = any_item("(3010,002E)", equals("(0008,0100)", "130333", 0));
        assert!(!top(&single_leaves, &data));
        let nested = any_item(
            "(300A,00B0)",
            any_item("(300A,0111)", equals("(300A,0112)", "0", 0)),
        );
        assert!(top(&nested, &data));
        assert!(!top(
            &any_item("(300A,0070)", present("(300A,0071)")),
            &data
        ));
        assert!(!top(
            &any_item("(300A,0071)", present("(300A,0071)")),
            &data
        ));
        assert!(!top(
            &any_item("(3010,002E)", present("/ (300A,00B0)")),
            &Tree::default()
        ));
    }

    #[test]
    fn anchors_reach_up_and_to_the_top() {
        let data = tree(serde_json::json!({
            "(300A,000C)": ["PATIENT"],
            "(300A,00B0)": [{
                "(300A,00D0)": ["1"],
                "(300A,0111)": [{"(300A,0112)": ["0"]}],
            }],
        }));
        let scope = data.walk(&[(0x300A_00B0, 0), (0x300A_0111, 0)]).unwrap();
        assert!(evaluate(&equals("(300A,0112)", "0", 0), &scope));
        assert!(evaluate(&equals(".. (300A,00D0)", "1", 0), &scope));
        assert!(evaluate(&equals(".. .. (300A,000C)", "PATIENT", 0), &scope));
        assert!(evaluate(&equals("/ (300A,000C)", "PATIENT", 0), &scope));
        assert!(
            !evaluate(&present("(300A,00D0)"), &scope),
            "not in this item"
        );
        assert!(
            !evaluate(&present(".. .. .. (300A,000C)"), &scope),
            "past the top"
        );
        assert!(evaluate(&not(present(".. .. .. (300A,000C)")), &scope));
        // Inside an item, `..` is the item that holds the sequence.
        let beam = &scope[..2];
        let first = any_item(
            "(300A,0111)",
            Expr::And {
                exprs: vec![
                    equals("(300A,0112)", "0", 0),
                    equals(".. (300A,00D0)", "1", 0),
                ],
            },
        );
        assert!(evaluate(&first, beam));
        assert!(!evaluate(&present("(300A,000C)"), &[]), "an empty scope");
    }

    #[test]
    fn and_or_and_not_combine() {
        let data = tree(serde_json::json!({"(300E,0002)": ["APPROVED"]}));
        let approved = equals("(300E,0002)", "APPROVED", 0);
        let rejected = equals("(300E,0002)", "REJECTED", 0);
        let both = Expr::And {
            exprs: vec![approved.clone(), rejected.clone()],
        };
        let either = Expr::Or {
            exprs: vec![approved.clone(), rejected.clone()],
        };
        assert!(!top(&both, &data));
        assert!(top(&either, &data));
        assert!(top(&not(rejected), &data));
        assert!(!top(&not(approved), &data));
    }

    fn rule(status: ConditionStatus, expr: Option<Expr>) -> ConditionRule {
        ConditionRule {
            id: "C.8-52|(300E,0004)".into(),
            table: "C.8-52".into(),
            source: Source {
                edition: "2026c".into(),
                part: "PS3.3".into(),
                xml_id: "para_1".into(),
            },
            status,
            expr,
            reason: String::new(),
        }
    }

    #[test]
    fn a_coded_rule_holds_or_not_and_one_not_checkable_says_nothing() {
        let coded = rule(
            ConditionStatus::Coded,
            Some(equals("(300E,0002)", "APPROVED", 0)),
        );
        let approved = tree(serde_json::json!({"(300E,0002)": ["APPROVED"]}));
        let unapproved = tree(serde_json::json!({"(300E,0002)": ["UNAPPROVED"]}));
        assert_eq!(coded.holds(&[&approved]), Some(true));
        assert_eq!(coded.holds(&[&unapproved]), Some(false));
        let not_checkable = rule(ConditionStatus::NotCheckable, None);
        assert_eq!(not_checkable.holds(&[&approved]), None);
    }

    /// One coded rule's two in-memory data sets: one where its condition
    /// holds and one where it does not.
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fixture {
        /// The rule's `id`.
        rule: String,
        /// The sequences and item indices from the top-level data set to the
        /// item that holds the attribute.
        at: Vec<(String, usize)>,
        holds: Value,
        fails: Value,
    }

    const FIXTURES_JSON: &str = include_str!("condition/fixtures.json");

    #[test]
    fn every_coded_rule_passes_its_fixtures() {
        let fixtures: Vec<Fixture> = serde_json::from_str(FIXTURES_JSON).unwrap();
        let rules: HashMap<&str, &ConditionRule> = crate::condition_rules()
            .iter()
            .map(|r| (r.id.as_str(), r))
            .collect();
        // The depths of the item that holds each attribute, by xml:id.
        let mut depths: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for row in crate::worklist() {
            depths
                .entry(row.xml_id.as_str())
                .or_default()
                .push(crate::tests::item_depth(row));
        }
        let mut seen = std::collections::HashSet::new();
        for fixture in &fixtures {
            let id = fixture.rule.as_str();
            let rule = rules
                .get(id)
                .unwrap_or_else(|| panic!("{id}: no such rule"));
            assert_eq!(rule.status, ConditionStatus::Coded, "{id} is not coded");
            assert!(seen.insert(id), "{id} has more than one fixture");
            let at: Vec<(u32, usize)> = fixture
                .at
                .iter()
                .map(|(tag, index)| {
                    let tag = TagPattern::parse(tag).filter(TagPattern::is_exact);
                    (tag.unwrap_or_else(|| panic!("{id}: bad tag")).value, *index)
                })
                .collect();
            let rows = depths
                .get(rule.source.xml_id.as_str())
                .unwrap_or_else(|| panic!("{id} is not in the worklist"));
            assert!(
                rows.contains(&at.len()),
                "{id}: `at` is {} deep, the attribute's items {rows:?}",
                at.len()
            );
            for (which, json, expected) in [
                ("holds", &fixture.holds, true),
                ("fails", &fixture.fails, false),
            ] {
                let data = Tree::from_json(json).unwrap_or_else(|e| panic!("{id} {which}: {e}"));
                let scope = data
                    .walk(&at)
                    .unwrap_or_else(|| panic!("{id} {which}: `at` is not in the data set"));
                assert_eq!(rule.holds(&scope), Some(expected), "{id} {which}");
            }
        }
        for rule in crate::condition_rules() {
            if rule.status == ConditionStatus::Coded {
                assert!(
                    seen.contains(rule.id.as_str()),
                    "{} has no fixture",
                    rule.id
                );
            }
        }
    }
}
