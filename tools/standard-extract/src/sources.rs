// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `sources` dataset: the Standard's text at each `xml:id` the
//! hand-coded rules cite, with the rules that cite it. The edition diff
//! compares it between editions to list the rules to re-review, offline,
//! without the DocBook XML of either edition.
//!
//! A rule cites a paragraph in a table cell. Its text is the whole table row
//! the cell is in, each cell rendered as the Standard prints it and the
//! cells joined with ` | `: a condition rule cites the first cell of its
//! attribute's row, and the condition is in the description cell of the
//! same row. A cell that spans rows, as the character-set terms do, gives
//! one text per row.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use roxmltree::Node;
use sigiledit_standard::schema::Row;
use sigiledit_standard::{Dataset, ModuleAttribute, Source, SourceText};

use crate::checked;
use crate::docbook::{Index, body_rows, normalize, render_blocks};
use crate::rules::{Rules, enclosing_table};

/// One citation of one hand-coded rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Citation {
    /// The rule as `file:key`, such as `vr:DS`.
    pub rule: String,
    /// The rule's key in its file, such as `DS`.
    pub key: String,
    /// The table the rule names.
    pub table: String,
    /// What the rule cites.
    pub source: Source,
}

impl Citation {
    fn new(file: &str, key: String, table: &str, source: &Source) -> Self {
        Self {
            rule: format!("{file}:{key}"),
            key,
            table: table.to_owned(),
            source: source.clone(),
        }
    }
}

/// Every citation of the hand-coded rules, one per rule, keyed as a
/// [`SourceText`] lists them: a VR rule by its VR, a character-set term by
/// its term, a condition rule and a reference exclusion by their `id` (the
/// key of the attribute's `modules` row), and a row of the reference map by
/// its key, `iod|module|path`.
pub fn citations(rules: &Rules) -> Vec<Citation> {
    let mut found = Vec::new();
    for rule in &rules.vr.rows {
        found.push(Citation::new("vr", rule.key(), &rule.table, &rule.source));
    }
    for term in &rules.charsets.rows {
        found.push(Citation::new(
            "charsets",
            term.key(),
            &term.table,
            &term.source,
        ));
    }
    for rule in &rules.conditions.rows {
        found.push(Citation::new(
            "conditions",
            rule.id.clone(),
            &rule.table,
            &rule.source,
        ));
    }
    for row in &rules.references.rows {
        found.push(Citation::new(
            "references",
            row.key(),
            &row.table,
            &row.source,
        ));
    }
    for exclusion in &rules.exclusions.rows {
        found.push(Citation::new(
            "reference_exclusions",
            exclusion.id.clone(),
            &exclusion.table,
            &exclusion.source,
        ));
    }
    found
}

/// The `sources` dataset of the hand-coded rules: one row per `xml:id` they
/// cite, from PS3.3 or PS3.5. See [`sources_from`].
pub fn sources_dataset(
    ps3_3: &Index,
    ps3_5: &Index,
    edition: &str,
    rules: &Rules,
    modules: &Dataset<ModuleAttribute>,
) -> Result<Dataset<SourceText>, String> {
    sources_from(ps3_3, ps3_5, edition, &citations(rules), modules)
}

/// The citations of one `xml:id`: the table they name and the rules.
#[derive(Default)]
struct Cited<'c> {
    tables: BTreeSet<&'c str>,
    rules: BTreeSet<&'c str>,
    keys: BTreeSet<&'c str>,
}

/// The `sources` dataset of `citations`: one row per part and `xml:id`, in
/// that order, with the text of the table rows the cited paragraph is in
/// and every rule that cites it. Its `location` is the key of the `modules`
/// row whose `xml_id` it is, or else `table|key` of the first rule citing
/// it. Fails if a citation names another part or edition, an `xml:id` the
/// part lacks, a table other than the one it is in, or a paragraph outside
/// the body rows of a table.
pub fn sources_from(
    ps3_3: &Index,
    ps3_5: &Index,
    edition: &str,
    citations: &[Citation],
    modules: &Dataset<ModuleAttribute>,
) -> Result<Dataset<SourceText>, String> {
    let mut cited: BTreeMap<(&str, &str), Cited> = BTreeMap::new();
    for citation in citations {
        let Citation {
            rule, key, table, ..
        } = citation;
        let source = &citation.source;
        if source.edition != edition {
            return Err(format!(
                "{rule}: cites edition {}, not {edition}",
                source.edition
            ));
        }
        let entry = cited
            .entry((source.part.as_str(), source.xml_id.as_str()))
            .or_default();
        entry.tables.insert(table);
        entry.rules.insert(rule);
        entry.keys.insert(key);
    }
    let mut rows_of: HashMap<(&str, &str), String> = HashMap::new();
    for row in &modules.rows {
        rows_of
            .entry((row.table.as_str(), row.xml_id.as_str()))
            .or_insert_with(|| row.key());
    }

    let mut rows = Vec::new();
    let mut tables = BTreeSet::new();
    for ((part, xml_id), cited) in cited {
        let index = match part {
            "PS3.3" => ps3_3,
            "PS3.5" => ps3_5,
            _ => return Err(format!("{xml_id}: cited in {part}, which no rule may cite")),
        };
        let [table] = cited.tables.iter().collect::<Vec<_>>()[..] else {
            return Err(format!(
                "{part} {xml_id}: cited in the tables {:?}",
                cited.tables
            ));
        };
        let node = index
            .get(xml_id)
            .ok_or_else(|| format!("{part} has no xml:id {xml_id}"))?;
        let within = enclosing_table(node);
        if within.as_deref() != Some(*table) {
            return Err(format!(
                "{part} {xml_id} is in table {within:?}, not {table}"
            ));
        }
        let text = row_texts(index, node);
        if text.is_empty() {
            return Err(format!(
                "{part} {xml_id} is not in a body row of table {table}"
            ));
        }
        let location = rows_of.get(&(*table, xml_id)).cloned().unwrap_or_else(|| {
            let key = cited.keys.first().copied().unwrap_or_default();
            format!("{table}|{key}")
        });
        tables.insert(table.to_string());
        rows.push(SourceText {
            part: part.to_owned(),
            xml_id: xml_id.to_owned(),
            table: table.to_string(),
            location,
            text,
            rules: cited.rules.iter().map(|r| r.to_string()).collect(),
            edition: edition.to_owned(),
        });
    }
    checked(Dataset {
        dataset: "sources".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3, PS3.5".to_owned(),
        tables: tables.into_iter().collect(),
        rows,
    })
}

/// The text of each body row of `node`'s table that has a cell holding
/// `node`: the row's cells, each as its paragraphs joined with a space,
/// joined with ` | `. None if `node` is in no body row.
fn row_texts(index: &Index, node: Node) -> Vec<String> {
    let Some(table) = node
        .ancestors()
        .find(|a| crate::docbook::is_docbook(a, "table"))
    else {
        return Vec::new();
    };
    body_rows(&table)
        .iter()
        .filter(|row| row.iter().any(|cell| node.ancestors().any(|a| a == *cell)))
        .map(|row| {
            let cells: Vec<String> = row
                .iter()
                .map(|cell| render_blocks(index, cell).join(" "))
                .collect();
            normalize(&cells.join(" | "))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use roxmltree::Document;
    use sigiledit_standard::ModuleRowKind;

    use super::*;
    #[cfg(feature = "standard-text")]
    use crate::rules::{
        charset_rules, condition_rules, reference_exclusion_rules, reference_rules, vr_rules,
    };

    /// A PS3.3 with a module table whose rows cite a section, a character
    /// set table whose term cell spans two rows, and a paragraph outside
    /// any table.
    const PS3_3: &str = r#"<book xmlns="http://docbook.org/ns/docbook" xmlns:xl="http://www.w3.org/1999/xlink"><subtitle>DICOM PS3.3 2026c</subtitle>
<section label="C.8.8.14" xml:id="sect_C.8.8.14"><title>RT Beams Module</title>
<para xml:id="para_outside">Not in a table.</para>
<table label="C.8-50" xml:id="table_C.8-50"><caption>RT Beams Module Attributes</caption>
<thead><tr><th><para>Attribute Name</para></th><th><para>Tag</para></th><th><para>Type</para></th><th><para>Attribute Description</para></th></tr></thead>
<tbody>
<tr><td><para xml:id="para_beams">Beam Sequence</para></td><td><para>(300A,00B0)</para></td><td><para>1</para></td><td><para>Beams.</para></td></tr>
<tr><td><para xml:id="para_gantry">&gt;Gantry Angle</para></td><td><para>(300A,011E)</para></td><td><para>1C</para></td>
<td><para>Required for the first item. See <xref linkend="sect_C.8.8.14" xrefstyle="select: label"/>.</para>
<para>Second paragraph.</para></td></tr>
</tbody></table>
</section>
<table label="C.12-3" xml:id="table_C.12-3"><tbody>
<tr><td rowspan="2"><para>Latin alphabet No. 1</para></td><td rowspan="2"><para xml:id="para_ir100">ISO 2022 IR 100</para></td><td><para>ESC 02/13 04/01</para></td><td/></tr>
<tr><td><para>ESC 02/08 04/02</para></td><td/></tr>
</tbody></table>
</book>"#;

    /// A PS3.5 with Table 6.2-1's DS row.
    const PS3_5: &str = r#"<book xmlns="http://docbook.org/ns/docbook"><subtitle>DICOM PS3.5 2026c</subtitle>
<table label="6.2-1" xml:id="table_6.2-1"><tbody>
<tr><td><para xml:id="para_ds">DS</para><para>Decimal String</para></td><td><para>A string.</para></td></tr>
</tbody></table>
</book>"#;

    fn citation(file: &str, key: &str, table: &str, part: &str, xml_id: &str) -> Citation {
        Citation::new(
            file,
            key.to_owned(),
            table,
            &Source {
                edition: "2026c".into(),
                part: part.into(),
                xml_id: xml_id.into(),
            },
        )
    }

    /// The `modules` rows of the fixture's Table C.8-50.
    fn modules() -> Dataset<ModuleAttribute> {
        let row = |path: &[&str], tag: &str, name: &str, xml_id: &str| ModuleAttribute {
            kind: ModuleRowKind::Attribute,
            depth: path.len() as u32,
            path: path.iter().map(|t| t.to_string()).collect(),
            tag: tag.into(),
            name: name.into(),
            attribute_type: "1".into(),
            include: String::new(),
            cid: String::new(),
            occurrence: 1,
            edition: "2026c".into(),
            table: "C.8-50".into(),
            xml_id: xml_id.into(),
        };
        Dataset {
            dataset: "modules".into(),
            edition: "2026c".into(),
            part: "PS3.3".into(),
            tables: vec!["C.8-50".into()],
            rows: vec![
                row(&[], "(300A,00B0)", "Beam Sequence", "para_beams"),
                row(
                    &["(300A,00B0)"],
                    "(300A,011E)",
                    "Gantry Angle",
                    "para_gantry",
                ),
            ],
        }
    }

    fn sources(citations: &[Citation]) -> Result<Dataset<SourceText>, String> {
        let ps3_3 = Document::parse(PS3_3).unwrap();
        let ps3_5 = Document::parse(PS3_5).unwrap();
        sources_from(
            &Index::new(&ps3_3),
            &Index::new(&ps3_5),
            "2026c",
            citations,
            &modules(),
        )
    }

    const GANTRY: &str = "C.8-50|(300A,00B0)/(300A,011E)";

    #[test]
    fn a_cited_row_is_its_cells_with_cross_references_resolved() {
        let dataset = sources(&[citation(
            "conditions",
            GANTRY,
            "C.8-50",
            "PS3.3",
            "para_gantry",
        )])
        .unwrap();
        assert_eq!(dataset.dataset, "sources");
        assert_eq!(dataset.part, "PS3.3, PS3.5");
        assert_eq!(dataset.tables, ["C.8-50"]);
        let [row] = dataset.rows.as_slice() else {
            panic!("{:?}", dataset.rows);
        };
        assert_eq!(row.key(), "PS3.3|para_gantry");
        assert_eq!(row.location, GANTRY, "the key of its modules row");
        assert_eq!(
            row.text,
            [
                ">Gantry Angle | (300A,011E) | 1C | Required for the first item. See \
              Section C.8.8.14. Second paragraph."
            ]
        );
        assert_eq!(row.rules, [format!("conditions:{GANTRY}")]);
    }

    #[test]
    fn a_term_cell_spanning_rows_gives_a_text_per_row() {
        let dataset = sources(&[citation(
            "charsets",
            "ISO 2022 IR 100",
            "C.12-3",
            "PS3.3",
            "para_ir100",
        )])
        .unwrap();
        let row = &dataset.rows[0];
        assert_eq!(
            row.text,
            [
                "Latin alphabet No. 1 | ISO 2022 IR 100 | ESC 02/13 04/01 |",
                "Latin alphabet No. 1 | ISO 2022 IR 100 | ESC 02/08 04/02 |",
            ]
        );
        assert_eq!(row.location, "C.12-3|ISO 2022 IR 100", "no modules row");
    }

    #[test]
    fn rules_citing_one_xml_id_share_a_row_and_parts_are_kept_apart() {
        let dataset = sources(&[
            citation(
                "references",
                "A.20.3-1|C.8-50|(300A,00B0)/(300A,011E)",
                "C.8-50",
                "PS3.3",
                "para_gantry",
            ),
            citation("vr", "DS", "6.2-1", "PS3.5", "para_ds"),
            citation("conditions", GANTRY, "C.8-50", "PS3.3", "para_gantry"),
        ])
        .unwrap();
        let keys: Vec<String> = dataset.rows.iter().map(Row::key).collect();
        assert_eq!(keys, ["PS3.3|para_gantry", "PS3.5|para_ds"]);
        assert_eq!(
            dataset.rows[0].rules,
            [
                format!("conditions:{GANTRY}"),
                "references:A.20.3-1|C.8-50|(300A,00B0)/(300A,011E)".to_owned(),
            ]
        );
        assert_eq!(dataset.rows[1].location, "6.2-1|DS");
        assert_eq!(dataset.rows[1].text, ["DS Decimal String | A string."]);
        assert_eq!(dataset.tables, ["6.2-1", "C.8-50"]);
    }

    #[test]
    fn a_citation_outside_a_table_row_or_its_table_fails() {
        // The paragraph is in no table at all.
        let error = sources(&[citation(
            "conditions",
            GANTRY,
            "C.8-50",
            "PS3.3",
            "para_outside",
        )])
        .unwrap_err();
        assert!(error.contains("is in table None"), "{error}");

        let error = sources(&[citation(
            "conditions",
            GANTRY,
            "C.8-50",
            "PS3.3",
            "para_missing",
        )])
        .unwrap_err();
        assert!(
            error.contains("PS3.3 has no xml:id para_missing"),
            "{error}"
        );

        let error = sources(&[citation("vr", "DS", "6.2-2", "PS3.5", "para_ds")]).unwrap_err();
        assert!(error.contains("not 6.2-2"), "{error}");
    }

    #[test]
    fn a_paragraph_in_a_table_but_not_a_body_row_fails() {
        let ps3_3 = Document::parse(
            r#"<book xmlns="http://docbook.org/ns/docbook"><table label="C.8-50" xml:id="table_C.8-50">
<thead><tr><th><para xml:id="para_head">Attribute Name</para></th></tr></thead><tbody/></table></book>"#,
        )
        .unwrap();
        let ps3_5 = Document::parse(PS3_5).unwrap();
        let error = sources_from(
            &Index::new(&ps3_3),
            &Index::new(&ps3_5),
            "2026c",
            &[citation(
                "conditions",
                GANTRY,
                "C.8-50",
                "PS3.3",
                "para_head",
            )],
            &modules(),
        )
        .unwrap_err();
        assert!(error.contains("not in a body row"), "{error}");
    }

    /// The `sources` dataset as stored, which `extract` writes. It quotes
    /// the Standard, so it is in the text folder, read only with the
    /// `standard-text` feature.
    #[cfg(feature = "standard-text")]
    const SOURCES_JSON: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/sigiledit-standard/text/sources.json"
    ));

    /// Fails when a rule was added, removed or re-cited without running
    /// `extract` again, so `sources.json` always lists every citation.
    #[cfg(feature = "standard-text")]
    #[test]
    fn every_citation_of_the_rules_is_in_exactly_one_sources_row() {
        let (vr, charsets, conditions, references, exclusions) = (
            vr_rules().unwrap(),
            charset_rules().unwrap(),
            condition_rules().unwrap(),
            reference_rules().unwrap(),
            reference_exclusion_rules().unwrap(),
        );
        let all = citations(&Rules {
            vr: &vr,
            charsets: &charsets,
            conditions: &conditions,
            references: &references,
            exclusions: &exclusions,
        });
        let bundled: Dataset<SourceText> = serde_json::from_str(SOURCES_JSON).unwrap();
        assert_eq!(bundled.violations(), Vec::<String>::new());

        let mut expected: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
        for citation in &all {
            let source = &citation.source;
            let entry = expected
                .entry(format!("{}|{}", source.part, source.xml_id))
                .or_insert_with(|| (citation.table.clone(), BTreeSet::new()));
            assert!(
                entry.1.insert(citation.rule.clone()),
                "{} is two rules",
                citation.rule
            );
        }
        let listed: BTreeMap<String, (String, BTreeSet<String>)> = bundled
            .rows
            .iter()
            .map(|r| {
                (
                    r.key(),
                    (r.table.clone(), r.rules.iter().cloned().collect()),
                )
            })
            .collect();
        assert_eq!(listed.len(), bundled.rows.len());
        let rules: usize = bundled.rows.iter().map(|r| r.rules.len()).sum();
        assert_eq!(rules, all.len(), "each rule is listed once");
        assert!(
            listed == expected,
            "text/sources.json does not list the rules' citations: run `extract` again"
        );
        assert_eq!(
            all.iter()
                .filter(|c| c.source.edition != bundled.edition)
                .count(),
            0
        );
    }
}
