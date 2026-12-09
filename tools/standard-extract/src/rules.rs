// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Checks of the hand-coded rules in `crates/sigiledit-standard/rules`
//! against the pinned Standard. The rules are not extracted, and nothing
//! here writes them; `extract` refuses to run if they do not match:
//!
//! - every rule cites the pinned edition and an `xml:id` that exists in the
//!   part it names, inside the table it names;
//! - the VR rules are the VRs of PS3.5 Table 6.2-1, in its order, each citing
//!   its VR's cell;
//! - the character-set rules are the Defined Terms of PS3.3 Tables C.12-2 to
//!   C.12-5, in their order, each citing its term's cell and listing the
//!   code elements, ISO registrations and escape sequences of the table;
//! - each condition rule, each row of the reference map and each of its
//!   exclusions cites an `xml:id` of PS3.3 inside the module or macro table
//!   it names: the first cell of its attribute's row.

use roxmltree::Node;
use sigiledit_standard::schema::{CHARSET_TABLES, Row, VR_TABLE, VRS};
use sigiledit_standard::{
    CharacterSetTerm, ConditionRule, Dataset, Reference, ReferenceExclusion, Source, VrRule,
};

use crate::checked;
use crate::docbook::{Index, body_rows, cell_text, first_xml_id, is_docbook, table_label};

/// The VR rules compiled into `sigiledit-standard`, checked against their
/// schema.
pub fn vr_rules() -> Result<Dataset<VrRule>, String> {
    let dataset = serde_json::from_str(sigiledit_standard::VR_RULES_JSON)
        .map_err(|e| format!("rules/vr.json: {e}"))?;
    checked(dataset)
}

/// The character-set rules compiled into `sigiledit-standard`, checked
/// against their schema.
pub fn charset_rules() -> Result<Dataset<CharacterSetTerm>, String> {
    let dataset = serde_json::from_str(sigiledit_standard::CHARSETS_JSON)
        .map_err(|e| format!("rules/charsets.json: {e}"))?;
    checked(dataset)
}

/// The condition rules of 1C and 2C attributes compiled into
/// `sigiledit-standard`, checked against their schema.
pub fn condition_rules() -> Result<Dataset<ConditionRule>, String> {
    let dataset = serde_json::from_str(sigiledit_standard::CONDITIONS_JSON)
        .map_err(|e| format!("rules/conditions.json: {e}"))?;
    checked(dataset)
}

/// The hand-curated reference map compiled into `sigiledit-standard`,
/// checked against its schema.
pub fn reference_rules() -> Result<Dataset<Reference>, String> {
    let dataset = serde_json::from_str(sigiledit_standard::REFERENCES_JSON)
        .map_err(|e| format!("rules/references.json: {e}"))?;
    checked(dataset)
}

/// The candidates left out of the reference map, compiled into
/// `sigiledit-standard`, checked against their schema.
pub fn reference_exclusion_rules() -> Result<Dataset<ReferenceExclusion>, String> {
    let dataset = serde_json::from_str(sigiledit_standard::REFERENCE_EXCLUSIONS_JSON)
        .map_err(|e| format!("rules/reference_exclusions.json: {e}"))?;
    checked(dataset)
}

/// The hand-coded rules `check_rules` checks, one dataset each.
pub struct Rules<'a> {
    /// `rules/vr.json`.
    pub vr: &'a Dataset<VrRule>,
    /// `rules/charsets.json`.
    pub charsets: &'a Dataset<CharacterSetTerm>,
    /// `rules/conditions.json`.
    pub conditions: &'a Dataset<ConditionRule>,
    /// `rules/references.json`.
    pub references: &'a Dataset<Reference>,
    /// `rules/reference_exclusions.json`.
    pub exclusions: &'a Dataset<ReferenceExclusion>,
}

/// The label of the table `node` is in, if any.
pub(crate) fn enclosing_table(node: Node) -> Option<String> {
    node.ancestors()
        .find(|a| is_docbook(a, "table"))
        .map(|t| table_label(&t))
}

/// Checks one citation: the pinned edition, and an `xml:id` of the cited
/// part that is inside `table`.
fn check_source(
    key: &str,
    source: &Source,
    table: &str,
    edition: &str,
    parts: &[(&str, &Index)],
    found: &mut Vec<String>,
) {
    if source.edition != edition {
        found.push(format!(
            "{key}: cites edition {}, not the pinned {edition}",
            source.edition
        ));
    }
    let Some((_, index)) = parts.iter().find(|(part, _)| *part == source.part) else {
        found.push(format!("{key}: cites {}, which no rule may", source.part));
        return;
    };
    match index.get(&source.xml_id) {
        None => found.push(format!(
            "{key}: {} has no xml:id {}",
            source.part, source.xml_id
        )),
        Some(node) => {
            let within = enclosing_table(node);
            if within.as_deref() != Some(table) {
                found.push(format!(
                    "{key}: {} is in table {within:?}, not {table}",
                    source.xml_id
                ));
            }
        }
    }
}

/// A Defined Term of a Table C.12 as the table gives it: the term (empty for
/// the default repertoire), its cell's `xml:id`, and each set's code
/// element, ISO registration and escape sequence.
type TableTerm = (String, Option<String>, Vec<(String, String, String)>);

/// The Defined Terms of the Table C.12 labelled `label`. A term's cells span
/// the rows of its sets, so a row whose term cell is the one above belongs
/// to the same term.
fn table_terms(ps3_3: &Index, label: &str) -> Result<Vec<TableTerm>, String> {
    let table = ps3_3.table(&format!("table_{label}"))?;
    // The columns of the ISO registration, escape sequence and code element.
    let columns = match label {
        "C.12-2" => Some((2, None, 4)),
        "C.12-3" | "C.12-4" => Some((4, Some(3), 6)),
        _ => None,
    };
    let mut terms: Vec<(Node, TableTerm)> = Vec::new();
    for (index, row) in body_rows(&table).iter().enumerate() {
        let Some(&cell) = row.get(1) else {
            return Err(format!("table {label}, row {}: no Defined Term", index + 1));
        };
        let designation = match columns {
            None => None,
            Some((iso, escape, element)) => {
                let text =
                    |column: usize| row.get(column).map(|c| cell_text(c)).unwrap_or_default();
                Some((
                    text(element),
                    text(iso),
                    escape.map(text).unwrap_or_default(),
                ))
            }
        };
        match terms.last_mut() {
            Some((last, (_, _, designations))) if *last == cell => {
                designations.extend(designation);
            }
            _ => {
                let term = match cell_text(&cell) {
                    none if none == "none" => String::new(),
                    term => term,
                };
                terms.push((
                    cell,
                    (term, first_xml_id(&cell), designation.into_iter().collect()),
                ));
            }
        }
    }
    Ok(terms.into_iter().map(|(_, term)| term).collect())
}

/// Checks the hand-coded rules against the pinned PS3.3 and PS3.5: see the
/// module. Gives a line to print, or every mismatch found.
pub fn check_rules(
    ps3_3: &Index,
    ps3_5: &Index,
    edition: &str,
    rules: &Rules,
) -> Result<String, String> {
    let Rules {
        vr,
        charsets,
        conditions,
        references,
        exclusions,
    } = *rules;
    let parts = [("PS3.3", ps3_3), ("PS3.5", ps3_5)];
    let mut found = Vec::new();
    for dataset in [
        &vr.edition,
        &charsets.edition,
        &conditions.edition,
        &references.edition,
        &exclusions.edition,
    ] {
        if dataset != edition {
            found.push(format!(
                "a rules file is stamped {dataset}, not the pinned {edition}"
            ));
        }
    }

    for rule in &vr.rows {
        check_source(
            &rule.key(),
            &rule.source,
            &rule.table,
            edition,
            &parts,
            &mut found,
        );
    }
    let table = ps3_5.table(&format!("table_{VR_TABLE}"))?;
    let standard: Vec<(String, Option<String>)> = body_rows(&table)
        .iter()
        .filter_map(|row| row.first())
        .map(|cell| {
            let first = cell.children().find(|n| is_docbook(n, "para"));
            (
                first.map(|p| cell_text(&p)).unwrap_or_default(),
                first_xml_id(cell),
            )
        })
        .collect();
    let mut listed: Vec<&str> = standard.iter().map(|(vr, _)| vr.as_str()).collect();
    listed.sort_unstable();
    if listed != VRS {
        found.push(format!(
            "Table {VR_TABLE} lists the VRs {listed:?}, not the {} of the schema",
            VRS.len()
        ));
    }
    let ours: Vec<(String, Option<String>)> = vr
        .rows
        .iter()
        .map(|r| (r.vr.clone(), Some(r.source.xml_id.clone())))
        .collect();
    if ours != standard {
        found.push(format!(
            "rules/vr.json does not list Table {VR_TABLE}'s VRs in its order, each citing its \
             cell: the table has {standard:?}"
        ));
    }

    for term in &charsets.rows {
        check_source(
            &term.key(),
            &term.source,
            &term.table,
            edition,
            &parts,
            &mut found,
        );
    }
    let mut standard = Vec::new();
    for label in CHARSET_TABLES {
        for term in table_terms(ps3_3, label)? {
            standard.push((label.to_owned(), term));
        }
    }
    let ours: Vec<(String, TableTerm)> = charsets
        .rows
        .iter()
        .map(|t| {
            let designations = if t.table == CHARSET_TABLES[3] {
                Vec::new()
            } else {
                t.designations
                    .iter()
                    .map(|d| {
                        let element = d.element.map(|e| format!("{e:?}")).unwrap_or_default();
                        (
                            element,
                            d.iso_registration.clone(),
                            d.escape_sequence.clone(),
                        )
                    })
                    .collect()
            };
            (
                t.table.clone(),
                (t.term.clone(), Some(t.source.xml_id.clone()), designations),
            )
        })
        .collect();
    for missing in standard.iter().filter(|t| !ours.contains(t)) {
        found.push(format!(
            "Table {} has the term {:?}, which rules/charsets.json lacks or gives otherwise: {missing:?}",
            missing.0, missing.1.0
        ));
    }
    for extra in ours.iter().filter(|t| !standard.contains(t)) {
        found.push(format!(
            "rules/charsets.json has the term {:?} in table {}, which the table does not: {extra:?}",
            extra.1.0, extra.0
        ));
    }
    if found.is_empty() && ours != standard {
        found.push("rules/charsets.json does not list the terms in the tables' order".to_owned());
    }

    for rule in &conditions.rows {
        check_source(
            &rule.id,
            &rule.source,
            &rule.table,
            edition,
            &parts[..1],
            &mut found,
        );
    }

    // A reference row cites its attribute's row once per place; each row
    // of PS3.3 is looked up once.
    let mut seen = std::collections::HashSet::new();
    for row in &references.rows {
        if seen.insert((&row.source, &row.table)) {
            check_source(
                &row.key(),
                &row.source,
                &row.table,
                edition,
                &parts[..1],
                &mut found,
            );
        }
    }
    for exclusion in &exclusions.rows {
        check_source(
            &exclusion.id,
            &exclusion.source,
            &exclusion.table,
            edition,
            &parts[..1],
            &mut found,
        );
    }

    if found.is_empty() {
        Ok(format!(
            "rules: {} VR rules, {} character-set terms, {} condition rules, {} references and \
             {} reference exclusions checked",
            vr.rows.len(),
            charsets.rows.len(),
            conditions.rows.len(),
            references.rows.len(),
            exclusions.rows.len()
        ))
    } else {
        Err(format!(
            "the hand-coded rules do not match edition {edition}:\n  {}",
            found.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use roxmltree::Document;

    use super::*;

    /// A PS3.5 with Table 6.2-1 as `rules` give it, and `extra` rows after.
    fn ps3_5(rules: &[VrRule], extra: &str) -> String {
        let mut rows = String::new();
        for rule in rules {
            let _ = write!(
                rows,
                r#"<tr><td><para xml:id="{}">{}</para><para>{}</para></td><td><para>Definition.</para></td></tr>"#,
                rule.source.xml_id, rule.vr, rule.name
            );
        }
        format!(
            r#"<book xmlns="http://docbook.org/ns/docbook"><subtitle>DICOM PS3.5 2026c</subtitle>
<table label="6.2-1" xml:id="table_6.2-1"><tbody>{rows}{extra}</tbody></table>
<table label="6.2-2" xml:id="table_6.2-2"><tbody><tr><td><para xml:id="elsewhere">X</para></td></tr></tbody></table>
</book>"#
        )
    }

    /// A PS3.3 with Tables C.12-2 to C.12-5 as `terms` give them, each
    /// term's description and term cells spanning its sets' rows, and a
    /// table for each table `cited` names, with a row for each `xml:id` it
    /// gives that table, in that row's first cell.
    fn ps3_3(terms: &[CharacterSetTerm], cited: &[(String, String)]) -> String {
        let mut tables = String::new();
        for label in CHARSET_TABLES {
            let _ = write!(
                tables,
                r#"<table label="{label}" xml:id="table_{label}"><tbody>"#
            );
            for term in terms.iter().filter(|t| t.table == label) {
                let span = term.designations.len();
                let text = if term.term.is_empty() {
                    "none"
                } else {
                    &term.term
                };
                let head = format!(
                    r#"<td rowspan="{span}"><para>{}</para></td><td rowspan="{span}"><para xml:id="{}">{text}</para></td>"#,
                    term.description, term.source.xml_id
                );
                for (index, d) in term.designations.iter().enumerate() {
                    let head = if index == 0 { head.as_str() } else { "" };
                    let element = d.element.map(|e| format!("{e:?}")).unwrap_or_default();
                    let cells = match label {
                        "C.12-2" => format!(
                            "<td><para>{}</para></td><td><para>94</para></td><td><para>{element}</para></td><td/>",
                            d.iso_registration
                        ),
                        "C.12-5" => "<td/>".to_owned(),
                        _ => format!(
                            "<td><para>ISO 2022</para></td><td><para>{}</para></td><td><para>{}</para></td><td><para>94</para></td><td><para>{element}</para></td><td/>",
                            d.escape_sequence, d.iso_registration
                        ),
                    };
                    let _ = write!(tables, "<tr>{head}{cells}</tr>");
                }
            }
            tables.push_str("</tbody></table>");
        }
        let mut labels: Vec<&str> = cited.iter().map(|(table, _)| table.as_str()).collect();
        labels.sort_unstable();
        labels.dedup();
        let mut seen = std::collections::HashSet::new();
        for label in labels {
            let _ = write!(
                tables,
                r#"<table label="{label}" xml:id="table_{label}"><tbody>"#
            );
            for (_, xml_id) in cited.iter().filter(|(table, _)| table == label) {
                if !seen.insert(xml_id) {
                    continue;
                }
                let _ = write!(
                    tables,
                    r#"<tr><td><para xml:id="{xml_id}">Name</para></td><td><para>(0000,0000)</para></td><td><para>1C</para></td><td><para>Required if so.</para></td></tr>"#
                );
            }
            tables.push_str("</tbody></table>");
        }
        format!(
            r#"<book xmlns="http://docbook.org/ns/docbook"><subtitle>DICOM PS3.3 2026c</subtitle>{tables}</book>"#
        )
    }

    /// The bundled rules.
    struct Bundled {
        vr: Dataset<VrRule>,
        charsets: Dataset<CharacterSetTerm>,
        conditions: Dataset<ConditionRule>,
        references: Dataset<Reference>,
        exclusions: Dataset<ReferenceExclusion>,
    }

    fn bundled() -> Bundled {
        Bundled {
            vr: vr_rules().unwrap(),
            charsets: charset_rules().unwrap(),
            conditions: condition_rules().unwrap(),
            references: reference_rules().unwrap(),
            exclusions: reference_exclusion_rules().unwrap(),
        }
    }

    impl Bundled {
        /// The table and `xml:id` each PS3.3 module citation names.
        fn cited(&self) -> Vec<(String, String)> {
            let conditions = self.conditions.rows.iter().map(|r| (&r.table, &r.source));
            let references = self.references.rows.iter().map(|r| (&r.table, &r.source));
            let exclusions = self.exclusions.rows.iter().map(|r| (&r.table, &r.source));
            conditions
                .chain(references)
                .chain(exclusions)
                .map(|(table, source)| (table.clone(), source.xml_id.clone()))
                .collect()
        }

        /// A PS3.3 that has every row these rules cite.
        fn ps3_3(&self) -> String {
            ps3_3(&self.charsets.rows, &self.cited())
        }
    }

    fn check(ps3_3_xml: &str, ps3_5_xml: &str, rules: &Bundled) -> Result<String, String> {
        let ps3_3 = Document::parse(ps3_3_xml).unwrap();
        let ps3_5 = Document::parse(ps3_5_xml).unwrap();
        check_rules(
            &Index::new(&ps3_3),
            &Index::new(&ps3_5),
            "2026c",
            &Rules {
                vr: &rules.vr,
                charsets: &rules.charsets,
                conditions: &rules.conditions,
                references: &rules.references,
                exclusions: &rules.exclusions,
            },
        )
    }

    #[test]
    fn the_bundled_rules_load_and_follow_their_schema() {
        let rules = bundled();
        assert_eq!(rules.vr.rows.len(), 34);
        assert_eq!(rules.charsets.rows.len(), 33);
        assert_eq!(rules.conditions.rows.len(), CONDITION_RULES);
        assert_eq!(rules.references.rows.len(), REFERENCES);
        assert_eq!(rules.exclusions.rows.len(), REFERENCE_EXCLUSIONS);
    }

    /// The number of condition rules in `rules/conditions.json`.
    const CONDITION_RULES: usize = 491;
    /// The number of rows in `rules/references.json`.
    const REFERENCES: usize = 330;
    /// The number of rows in `rules/reference_exclusions.json`.
    const REFERENCE_EXCLUSIONS: usize = 10;

    #[test]
    fn rules_that_match_the_standard_pass() {
        let rules = bundled();
        assert_eq!(
            check(&rules.ps3_3(), &ps3_5(&rules.vr.rows, ""), &rules),
            Ok(format!(
                "rules: 34 VR rules, 33 character-set terms, {CONDITION_RULES} condition rules, \
                 {REFERENCES} references and {REFERENCE_EXCLUSIONS} reference exclusions checked"
            ))
        );
    }

    #[test]
    fn a_citation_of_a_missing_xml_id_fails() {
        let mut rules = bundled();
        let xml = ps3_5(&rules.vr.rows, "");
        rules.vr.rows[3].source.xml_id = "para_missing".into();
        let error = check(&rules.ps3_3(), &xml, &rules).unwrap_err();
        assert!(
            error.contains("PS3.5 has no xml:id para_missing"),
            "{error}"
        );
    }

    #[test]
    fn a_citation_outside_its_table_or_of_another_edition_fails() {
        let mut rules = bundled();
        let xml = ps3_5(&rules.vr.rows, "");
        rules.vr.rows[0].source.xml_id = "elsewhere".into();
        rules.vr.rows[1].source.edition = "2026b".into();
        let error = check(&rules.ps3_3(), &xml, &rules).unwrap_err();
        assert!(
            error.contains("elsewhere is in table Some(\"6.2-2\")"),
            "{error}"
        );
        assert!(error.contains("AS: cites edition 2026b"), "{error}");
    }

    #[test]
    fn a_condition_rule_citing_a_missing_xml_id_or_outside_its_table_fails() {
        let mut rules = bundled();
        let xml = rules.ps3_3();
        let ps3_5_xml = ps3_5(&rules.vr.rows, "");
        let conditions = &mut rules.conditions;
        let other_table = conditions
            .rows
            .iter()
            .find(|r| r.table != conditions.rows[1].table)
            .unwrap()
            .source
            .xml_id
            .clone();
        conditions.rows[0].source.xml_id = "para_missing".into();
        conditions.rows[1].source.xml_id = other_table;
        let error = check(&xml, &ps3_5_xml, &rules).unwrap_err();
        let conditions = &rules.conditions;
        assert!(
            error.contains(&format!(
                "{}: PS3.3 has no xml:id para_missing",
                conditions.rows[0].id
            )),
            "{error}"
        );
        assert!(
            error.contains(&format!(
                "{}: {} is in table",
                conditions.rows[1].id, conditions.rows[1].source.xml_id
            )),
            "{error}"
        );

        let mut rules = bundled();
        rules.conditions.edition = "2026b".into();
        let error = check(&xml, &ps3_5_xml, &rules).unwrap_err();
        assert!(error.contains("stamped 2026b"), "{error}");
    }

    #[test]
    fn a_reference_or_exclusion_citing_a_missing_xml_id_or_outside_its_table_fails() {
        let mut rules = bundled();
        let xml = rules.ps3_3();
        let ps3_5_xml = ps3_5(&rules.vr.rows, "");
        // A row of the map cites a row that is not in PS3.3.
        rules.references.rows[0].source.xml_id = "para_missing".into();
        let missing = rules.references.rows[0].key();
        // An exclusion cites a row of another table.
        let other_table = rules
            .references
            .rows
            .iter()
            .find(|r| r.table != rules.exclusions.rows[0].table)
            .unwrap()
            .source
            .xml_id
            .clone();
        rules.exclusions.rows[0].source.xml_id = other_table.clone();
        let error = check(&xml, &ps3_5_xml, &rules).unwrap_err();
        assert!(
            error.contains(&format!("{missing}: PS3.3 has no xml:id para_missing")),
            "{error}"
        );
        assert!(
            error.contains(&format!(
                "{}: {other_table} is in table",
                rules.exclusions.rows[0].id
            )),
            "{error}"
        );

        let mut rules = bundled();
        rules.references.edition = "2026b".into();
        rules.exclusions.rows[1].source.edition = "2026b".into();
        let error = check(&xml, &ps3_5_xml, &rules).unwrap_err();
        assert!(error.contains("stamped 2026b"), "{error}");
        assert!(
            error.contains(&format!(
                "{}: cites edition 2026b",
                rules.exclusions.rows[1].id
            )),
            "{error}"
        );
    }

    #[test]
    fn a_vr_the_rules_lack_fails() {
        let rules = bundled();
        let extra = r#"<tr><td><para xml:id="para_xx">XX</para><para>New</para></td></tr>"#;
        let error = check(&rules.ps3_3(), &ps3_5(&rules.vr.rows, extra), &rules).unwrap_err();
        assert!(error.contains("not the 34 of the schema"), "{error}");
        assert!(error.contains("does not list Table 6.2-1's VRs"), "{error}");
    }

    #[test]
    fn a_term_the_rules_lack_or_give_otherwise_fails() {
        let mut rules = bundled();
        let xml = rules.ps3_3();
        let ps3_5_xml = ps3_5(&rules.vr.rows, "");
        let gbk = rules.charsets.rows.pop().unwrap();
        assert_eq!(gbk.term, "GBK");
        let error = check(&xml, &ps3_5_xml, &rules).unwrap_err();
        assert!(error.contains("has the term \"GBK\""), "{error}");

        let mut rules = bundled();
        let latin1 = rules
            .charsets
            .rows
            .iter_mut()
            .find(|t| t.term == "ISO 2022 IR 100")
            .unwrap();
        latin1.designations[0].escape_sequence = "ESC 02/13 04/02".into();
        let error = check(&xml, &ps3_5_xml, &rules).unwrap_err();
        assert!(error.contains("\"ISO 2022 IR 100\""), "{error}");
    }

    #[test]
    fn spanned_term_cells_group_their_sets() {
        let charsets = charset_rules().unwrap();
        let xml = ps3_3(&charsets.rows, &[]);
        let doc = Document::parse(&xml).unwrap();
        let terms = table_terms(&Index::new(&doc), "C.12-3").unwrap();
        let (term, _, designations) = &terms[1];
        assert_eq!(term, "ISO 2022 IR 100");
        assert_eq!(
            designations,
            &[
                ("G1".into(), "ISO-IR 100".into(), "ESC 02/13 04/01".into()),
                ("G0".into(), "ISO-IR 6".into(), "ESC 02/08 04/02".into()),
            ]
        );
        let terms = table_terms(&Index::new(&doc), "C.12-2").unwrap();
        assert_eq!(terms[0].0, "", "the default repertoire's term is none");
    }
}
