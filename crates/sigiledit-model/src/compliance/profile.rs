// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules of the IHE-RO profiles (requirement 13.1) checked on one open
//! file: see the module documentation of [`super`].

use std::sync::Arc;

use sigiledit_standard::{self as standard, AttributeTree, Profile, ProfileRule, TagPattern};

use super::missing_target;
use super::tree::Tree;
use super::{CheckKind, Checker, Finding, Origin, Outcome, Place, Rule, RuleId, RuleResult};
use crate::tags::card::iod_of;
use crate::tags::path::{NodePath, Part};
use crate::text::charset_of;
use crate::workspace::{OpenFile, Workspace};

/// The label of a finding of a profile rule.
pub const PROFILE_LABEL: &str = "Profile rule";

/// A profile rule that names an IOD, with its path as tags: the sequences,
/// then the attribute.
#[derive(Debug)]
pub(super) struct Coded {
    rule: &'static ProfileRule,
    path: Vec<u32>,
}

/// One place a rule's path reaches: the data sets from the top level to
/// the item, the item's path (`None` at the top level), and the sequence
/// element that holds the item.
struct Reached<'t> {
    scope: Vec<&'t Tree<'t>>,
    item: Option<NodePath>,
    sequence: Option<NodePath>,
}

impl Checker {
    /// The rules of `profile` that name the IOD `table`, in the order of
    /// the documents.
    fn profile_rules(&mut self, profile: Profile, table: &str) -> Arc<Vec<Coded>> {
        self.profile_rules
            .entry((profile, table.to_owned()))
            .or_insert_with(|| {
                Arc::new(
                    standard::profile_rules_for(profile)
                        .into_iter()
                        .filter(|rule| rule.iods.iter().any(|iod| iod == table))
                        .filter_map(|rule| {
                            let path: Option<Vec<u32>> = rule
                                .path
                                .iter()
                                .map(|text| {
                                    TagPattern::parse(text)
                                        .filter(TagPattern::is_exact)
                                        .map(|tag| tag.value)
                                })
                                .collect();
                            path.filter(|path| !path.is_empty())
                                .map(|path| Coded { rule, path })
                        })
                        .collect(),
                )
            })
            .clone()
    }

    /// The results of the rules of `profile` on `open`'s own content: each
    /// rule that names its IOD, at each item its path reaches.
    pub(super) fn profile(
        &mut self,
        workspace: &Workspace,
        open: &OpenFile,
        profile: Profile,
    ) -> Vec<RuleResult> {
        let file = &open.file;
        let Some((table, _)) = iod_of(file) else {
            return Vec::new();
        };
        let rules = self.profile_rules(profile, &table);
        if rules.is_empty() {
            return Vec::new();
        }
        let charset = charset_of(file);
        let order = file.transfer_syntax.byte_order;
        let tree = Tree::new(&file.body, &charset, order);
        let mut out = Vec::new();
        for coded in rules.iter() {
            let source = coded.rule;
            let (&attribute, sequences) = coded.path.split_last().expect("a path");
            let rule = self.rule(RuleId::profile(&source.id), |id| Rule {
                id,
                origin: Origin::Profile(source.profile),
                check: CheckKind::Profile,
                summary: source.summary.clone(),
                text: requirement(source),
                section: source.citation(),
                url: source.source_url(),
            });
            let mut reached = Vec::new();
            reach(&mut vec![&tree], None, None, sequences, &mut reached);
            for Reached {
                scope,
                item,
                sequence,
            } in reached
            {
                let trees: Vec<&dyn AttributeTree> =
                    scope.iter().map(|t| *t as &dyn AttributeTree).collect();
                let outcome = match source.is_met(&trees) {
                    None => Outcome::NotChecked {
                        reason: source.reason.as_str(),
                    },
                    Some(true) => Outcome::Passed,
                    Some(false) => {
                        let here = scope.last().expect("a place");
                        let found = here.set.elements.iter().position(|e| e.tag == attribute);
                        let place = match found {
                            Some(index) => Place::Element(match &item {
                                None => NodePath::top(Part::Body, index, attribute),
                                Some(item) => {
                                    item.element_at(index, attribute).expect("an item path")
                                }
                            }),
                            // An attribute the IOD defines here is listed
                            // where it would be added, as a DICOM missing
                            // attribute is. One the IOD does not define here,
                            // such as one the bundled edition has retired,
                            // could not be added there, so its finding is on
                            // the sequence that holds the item.
                            None => match sequence {
                                Some(sequence)
                                    if standard::locate(&table, &coded.path).is_empty() =>
                                {
                                    Place::Element(sequence)
                                }
                                _ => Place::Missing {
                                    target: missing_target(workspace, open, &item, &charset, order),
                                    tag: attribute,
                                },
                            },
                        };
                        Outcome::Failed(vec![Finding {
                            rule: rule.id.clone(),
                            label: PROFILE_LABEL.to_owned(),
                            message: message(source),
                            citation: rule.section.clone(),
                            url: rule.url.clone(),
                            place,
                        }])
                    }
                };
                out.push(RuleResult {
                    file: open.id,
                    rule: rule.clone(),
                    attribute,
                    outcome,
                });
            }
        }
        out
    }
}

/// The requirement in full: as the Technical Framework words it, with the
/// `standard-text` feature, and otherwise the rule's own summary.
fn requirement(rule: &ProfileRule) -> String {
    standard::profile_text(rule).map_or_else(|| rule.summary.clone(), str::to_owned)
}

/// *Not met: RT Plan Label is present with a value. RT Plan Label
/// (300A,0002) R+: …. IHE-RO TPPC · RO TF-3 § 7.4.4.1.2.*: what is not met,
/// in the rule's own words, the requirement as the document writes it, and
/// the rule's source, as a DICOM finding's message orders them. Without the
/// Technical Framework's text (the `standard-text` feature), what is not
/// met and the source: *Not met: RT Plan Label is present with a value.
/// IHE-RO TPPC · RO TF-3 § 7.4.4.1.2.*
fn message(rule: &ProfileRule) -> String {
    message_with(rule, standard::profile_text(rule))
}

fn message_with(rule: &ProfileRule, text: Option<&str>) -> String {
    let summary = rule.summary.trim().trim_end_matches('.');
    let citation = rule.citation();
    match text {
        Some(text) => format!(
            "Not met: {summary}. {}. {citation}.",
            text.trim().trim_end_matches('.')
        ),
        None => format!("Not met: {summary}. {citation}."),
    }
}

/// Each place the sequences `rest` reach from the last data set of
/// `scope`: the item `item` itself when there are none, and otherwise each
/// item of the first sequence with the next tag, as the conditions read it.
/// A sequence missing, or with no items, reaches no place.
fn reach<'t>(
    scope: &mut Vec<&'t Tree<'t>>,
    item: Option<NodePath>,
    sequence: Option<NodePath>,
    rest: &[u32],
    reached: &mut Vec<Reached<'t>>,
) {
    let Some((&tag, rest)) = rest.split_first() else {
        reached.push(Reached {
            scope: scope.clone(),
            item,
            sequence,
        });
        return;
    };
    let here: &'t Tree<'t> = scope.last().expect("a place");
    let Some(index) = here.set.elements.iter().position(|e| e.tag == tag) else {
        return;
    };
    let Some(items) = here.items.get(&tag) else {
        return;
    };
    let path = match &item {
        None => NodePath::top(Part::Body, index, tag),
        Some(item) => item.element_at(index, tag).expect("an item path"),
    };
    for (number, child) in items.iter().enumerate() {
        scope.push(child);
        reach(
            scope,
            path.item_at(number),
            Some(path.clone()),
            rest,
            reached,
        );
        scope.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tppc_042() -> &'static ProfileRule {
        standard::profile_rule("TPPC:042").expect("TPPC:042 is a rule")
    }

    // @unit: without the Technical Framework's text, an IHE-RO requirement
    // that is not met shows its citation and what is not met in our own
    // words, and quotes nothing.
    #[test]
    fn without_the_text_a_requirement_shows_its_citation_and_summary() {
        let rule = tppc_042();
        let message = message_with(rule, None);
        assert_eq!(
            message,
            format!(
                "Not met: {}. {}.",
                rule.summary.trim_end_matches('.'),
                rule.citation()
            )
        );
        assert!(message.starts_with("Not met: "), "{message}");
        assert!(
            message.contains(". IHE-RO TPPC · RO TF-3 § "),
            "the source comes last: {message}"
        );
        assert!(rule.source_url().starts_with("https://"));
        if !standard::has_text() {
            assert_eq!(standard::profile_text(rule), None);
            assert_eq!(super::message(rule), message);
            assert_eq!(requirement(rule), rule.summary);
        }
    }

    // @unit: what is not met comes first, then the requirement, then its
    // source.
    #[test]
    fn with_a_text_the_message_quotes_it_after_what_is_not_met() {
        let rule = tppc_042();
        assert_eq!(
            message_with(rule, Some("A requirement.")),
            format!(
                "Not met: {}. A requirement. {}.",
                rule.summary.trim_end_matches('.'),
                rule.citation()
            )
        );
    }

    /// With the Technical Framework's text, the rule and its message read
    /// as before: the requirement as the document words it.
    #[cfg(feature = "standard-text")]
    #[test]
    fn with_the_text_the_requirement_is_quoted() {
        let rule = tppc_042();
        let text = standard::profile_text(rule).expect("the text is bundled");
        assert_eq!(requirement(rule), text);
        assert_eq!(super::message(rule), message_with(rule, Some(text)));
    }
}
