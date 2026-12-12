// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tag info card (requirement 3.8) as the window draws it: the
//! [`TagCard`] that [`sigiledit_model::tags::card`] builds from the bundled
//! DICOM Standard, as the texts of one [`TagCardData`], with the Fix of
//! each of its warnings whose fix is clear (13.2).

use std::rc::Rc;

use slint::{ModelRc, VecModel};

use sigiledit_model::tags::card::{TagCard, terms_lines};

use crate::tag_table::CardFix;
use crate::ui::{TagCardData, TagCardFix};

/// The label of "Fix all of this kind".
pub const FIX_ALL_LABEL: &str = "Fix all of this kind";

/// Joins the segments of the card's path.
pub const PATH_SEPARATOR: &str = " › ";

/// `card` as the window draws it, offering `fixes`.
pub fn ui_card(card: &TagCard, fixes: &[CardFix]) -> TagCardData {
    let lines = terms_lines(&card.terms);
    let line = |index: usize| lines.get(index).cloned().unwrap_or_default();
    let ((terms_label, terms), (terms_label2, terms2)) = (line(0), line(1));
    let vr = if card.vr_name.is_empty() {
        card.vr.clone()
    } else {
        format!("{} · {}", card.vr, card.vr_name)
    };
    let (ps33_label, ps33_url) = card
        .links
        .ps33
        .as_ref()
        .map(|link| (link.label.clone(), link.url.clone()))
        .unwrap_or_default();
    let (ps36_label, ps36_url) = card
        .links
        .ps36
        .as_ref()
        .map(|link| (link.label.clone(), link.url.clone()))
        .unwrap_or_default();
    TagCardData {
        path: card.path.join(PATH_SEPARATOR).into(),
        name: card.name.clone().into(),
        tag_keyword: format!("{} · {}", card.tag, card.keyword).into(),
        type_chip: card.type_chip().unwrap_or_default().into(),
        vr: vr.into(),
        vm: card.vm.clone().into(),
        module: card.module_text().into(),
        in_this_file: card.in_this_file().into(),
        state_warn: card.state_warns(),
        definition: card.definition_text().into(),
        definition_url: card
            .definition_link()
            .map(|link| link.url)
            .unwrap_or_default()
            .into(),
        terms_label: terms_label.into(),
        terms: terms.into(),
        terms_label2: terms_label2.into(),
        terms2: terms2.into(),
        condition: card.condition_text().unwrap_or_default().into(),
        condition_url: card
            .condition_link()
            .map(|link| link.url)
            .unwrap_or_default()
            .into(),
        compliance: card.compliance_lines().join("\n").into(),
        compliance_warn: card.compliance_warns(),
        not_defined: card
            .not_defined
            .as_ref()
            .map(|why| why.note())
            .unwrap_or_default()
            .into(),
        ps33_label: ps33_label.into(),
        ps33_url: ps33_url.into(),
        ps36_label: ps36_label.into(),
        ps36_url: ps36_url.into(),
        innolitics_url: card.links.innolitics.clone().unwrap_or_default().into(),
        edition_text: format!("Bundled standard: DICOM {}", card.edition).into(),
        fixes: ModelRc::from(Rc::new(VecModel::from(
            fixes.iter().map(ui_fix).collect::<Vec<_>>(),
        ))),
    }
}

/// One warning's Fix as the card draws it: its button, and "Fix all of this
/// kind" beside it when it is offered.
fn ui_fix(fix: &CardFix) -> TagCardFix {
    let label = fix.fix.label();
    let (all_label, all_accessible) = match &fix.all {
        Some(plan) => (
            FIX_ALL_LABEL.to_owned(),
            format!(
                "{FIX_ALL_LABEL}: {label} in {}",
                sigiledit_model::tree::labels::count_text(plan.files, "file", "files")
            ),
        ),
        None => (String::new(), String::new()),
    };
    TagCardFix {
        entry: fix.entry as i32,
        accessible: format!("Fix: {label}").into(),
        label: label.into(),
        all_label: all_label.into(),
        all_accessible: all_accessible.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::tags::card::{
        CardLinks, ConditionText, Definition, Link, NotDefined, Placement, Term, ValueState,
    };
    use sigiledit_standard::ValueKind;

    fn card() -> TagCard {
        TagCard {
            path: vec![
                "RT Plan".into(),
                "RT Beams Module".into(),
                "Beam Type".into(),
            ],
            name: "Beam Type".into(),
            tag: "(300A,00C4)".into(),
            keyword: "BeamType".into(),
            vr: "CS".into(),
            vr_name: "Code String".into(),
            vm: "1".into(),
            placements: vec![Placement {
                iod_name: "RT Plan".into(),
                module: "RT Beams".into(),
                module_table: "C.8-50".into(),
                attribute_type: "1".into(),
                condition: ConditionText::NotApplicable(
                    "None. Type 1: must be present with a value.",
                ),
            }],
            definition: Definition::Text(vec!["Motion characteristic of Beam.".into()]),
            terms: vec![
                Term {
                    value: "STATIC".into(),
                    kind: ValueKind::Enumerated,
                    position: 0,
                },
                Term {
                    value: "DYNAMIC".into(),
                    kind: ValueKind::Enumerated,
                    position: 0,
                },
            ],
            state: ValueState::Present,
            term_check: sigiledit_model::tags::card::term_check(
                &["FOO".to_owned()],
                &[Term {
                    value: "STATIC".into(),
                    kind: ValueKind::Enumerated,
                    position: 0,
                }],
            ),
            links: CardLinks {
                ps33: Some(Link {
                    label: "PS3.3 2026c · Table C.8-50".into(),
                    url: "https://example.invalid/3".into(),
                }),
                ps36: None,
                innolitics: Some("https://example.invalid/i".into()),
            },
            edition: "2026c".into(),
            not_defined: None,
            private_creator: None,
            compliance: None,
            profiles: Vec::new(),
        }
    }

    #[test]
    fn the_card_reads_as_the_page_draws_it() {
        let data = ui_card(&card(), &[]);
        assert_eq!(data.path, "RT Plan › RT Beams Module › Beam Type");
        assert_eq!(data.tag_keyword, "(300A,00C4) · BeamType");
        assert_eq!(data.type_chip, "Type 1 here");
        assert_eq!(data.vr, "CS · Code String");
        assert_eq!(data.module, "RT Beams");
        assert_eq!(data.in_this_file, "Present: FOO is not an enumerated value");
        assert!(data.state_warn);
        assert_eq!(
            (data.terms_label.as_str(), data.terms.as_str()),
            ("Enumerated values:", "STATIC, DYNAMIC")
        );
        assert_eq!(data.terms_label2, "");
        assert_eq!(
            data.condition,
            "None. Type 1: must be present with a value."
        );
        assert_eq!(data.not_defined, "");
        assert_eq!(data.ps33_label, "PS3.3 2026c · Table C.8-50");
        assert_eq!((data.ps36_label.as_str(), data.ps36_url.as_str()), ("", ""));
        assert_eq!(data.innolitics_url, "https://example.invalid/i");
        assert_eq!(data.edition_text, "Bundled standard: DICOM 2026c");
    }

    // @unit: without the Standard's text, the definition and the condition
    // are citations the page draws as links to the Standard.
    #[test]
    fn a_cited_definition_and_condition_carry_their_links() {
        let text = ui_card(&card(), &[]);
        assert_eq!(text.definition, "Motion characteristic of Beam.");
        assert_eq!(
            (text.definition_url.as_str(), text.condition_url.as_str()),
            ("", ""),
            "text and a Type note are not links"
        );
        let citation = sigiledit_standard::Citation {
            part: "PS3.3".into(),
            section: "C.8.8.14".into(),
            table: "C.8-50".into(),
            url: "https://example.invalid/3#table_C.8-50".into(),
        };
        let mut cited = card();
        cited.definition = Definition::Cited(citation.clone());
        cited.placements[0].attribute_type = "1C".into();
        cited.placements[0].condition = ConditionText::Cited(citation);
        let data = ui_card(&cited, &[]);
        assert_eq!(data.definition, "PS3.3 C.8.8.14, Table C.8-50");
        assert_eq!(
            data.definition_url,
            "https://example.invalid/3#table_C.8-50"
        );
        assert_eq!(data.condition, "PS3.3 C.8.8.14, Table C.8-50");
        assert_eq!(data.condition_url, "https://example.invalid/3#table_C.8-50");
        assert!(
            cited
                .urls()
                .contains(&"https://example.invalid/3#table_C.8-50".to_owned()),
            "the window opens only the card's own links"
        );
    }

    // @req-13.2 @unit: the *Compliance* line, in `warn` with a finding.
    #[test]
    fn the_compliance_line_reads_as_the_page_draws_it() {
        assert_eq!(ui_card(&card(), &[]).compliance, "Not checked yet");
        let clean = card().with_findings(&[]);
        let data = ui_card(&clean, &[]);
        assert_eq!(data.compliance, "No issues under DICOM 2026c");
        assert!(!data.compliance_warn);
        let mut warned = card();
        warned.compliance = Some(vec![
            sigiledit_model::tags::ComplianceEntry {
                label: "Not enumerated".into(),
                rule: "\"ARC\" is not an Enumerated Value; … DICOM PS3.3 2026c · Table C.8-50."
                    .into(),
                citation: "PS3.3 2026c · Table C.8-50".into(),
            },
            sigiledit_model::tags::ComplianceEntry {
                label: "VM".into(),
                rule: "Beam Type has 2 values. … DICOM PS3.3 2026c · Table C.8-50.".into(),
                citation: "PS3.3 2026c · Table C.8-50".into(),
            },
        ]);
        let data = ui_card(&warned, &[]);
        assert_eq!(
            data.compliance,
            "\"ARC\" is not an Enumerated Value; … DICOM PS3.3 2026c · Table C.8-50.\n\
             Beam Type has 2 values. … DICOM PS3.3 2026c · Table C.8-50."
        );
        assert!(data.compliance_warn);
    }

    // @req-13.2 @unit: each warning's Fix is drawn with its label, and "Fix
    // all of this kind" beside it only where it is offered.
    #[test]
    fn the_card_carries_each_fix_and_fix_all() {
        use sigiledit_model::{FileId, Finding, Fix, FixAllPlan, Place, RuleId};
        use slint::Model;
        let finding = Finding {
            rule: RuleId("dicom:enumerated:C.8-50|(300A,00B0)/(300A,00C4)".into()),
            label: "Not enumerated".into(),
            message: String::new(),
            citation: String::new(),
            url: String::new(),
            place: Place::Element(sigiledit_model::NodePath::top(
                sigiledit_model::Part::Body,
                3,
                0x300A_00C4,
            )),
        };
        let fixes = [
            CardFix {
                entry: 0,
                file: FileId(0),
                finding: finding.clone(),
                fix: Fix::SetTerm("STATIC".into()),
                all: Some(FixAllPlan {
                    fix: Fix::SetTerm("STATIC".into()),
                    targets: Vec::new(),
                    files: 3,
                    patients: 1,
                }),
            },
            CardFix {
                entry: 2,
                file: FileId(0),
                finding,
                fix: Fix::AddEmpty,
                all: None,
            },
        ];
        let data = ui_card(&card(), &fixes);
        let drawn: Vec<TagCardFix> = data.fixes.iter().collect();
        assert_eq!(drawn.len(), 2);
        assert_eq!(drawn[0].entry, 0);
        assert_eq!(drawn[0].label, "Set to STATIC");
        assert_eq!(drawn[0].accessible, "Fix: Set to STATIC");
        assert_eq!(drawn[0].all_label, FIX_ALL_LABEL);
        assert_eq!(
            drawn[0].all_accessible,
            "Fix all of this kind: Set to STATIC in 3 files"
        );
        assert_eq!(drawn[1].entry, 2);
        assert_eq!(drawn[1].label, "Add empty");
        assert_eq!(drawn[1].all_label, "");
        assert_eq!(ui_card(&card(), &[]).fixes.row_count(), 0);
    }

    #[test]
    fn a_card_not_defined_here_says_why() {
        let mut card = card();
        card.placements.clear();
        card.terms.clear();
        card.term_check = None;
        card.vr_name.clear();
        card.not_defined = Some(NotDefined::NotInIod {
            iod_name: "RT Plan".into(),
        });
        let data = ui_card(&card, &[]);
        assert_eq!(data.type_chip, "");
        assert_eq!(data.condition, "");
        assert_eq!(data.vr, "CS");
        assert_eq!(data.terms_label, "");
        assert_eq!(
            data.not_defined,
            "Not defined in the RT Plan IOD at this location."
        );
    }
}
