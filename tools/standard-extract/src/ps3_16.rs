// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The dataset drawn from PS3.16: `context_groups`, the coded values of the
//! context groups the RT IODs' modules reference in PS3.3, and of the groups
//! those include.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use roxmltree::Node;
use sigiledit_standard::schema::Row;
use sigiledit_standard::{
    ContextGroupCode, ContextGroupRowKind, Dataset, Iod, ModuleAttribute, ModuleRowKind,
};

use crate::checked;
use crate::docbook::{
    Index, body_rows, cell_text, cid_link, cids, first_xml_id, is_docbook, nesting, render,
    table_headers, table_label, xml_id,
};
use crate::ps3_3::{Notes, number_repeats};

pub use sigiledit_standard::schema::RT_IODS;

/// The headers a context group's table must have, in any order and case,
/// among others it may have, such as `SNOMED-RT ID`.
const CODE_HEADERS: [&str; 3] = ["coding scheme designator", "code value", "code meaning"];

/// The numbers of the context groups the IODs named `names` reference: those
/// linked from any cell of any row of their module tables, and of every
/// macro table those include, in PS3.3. Every cell is read, not only the
/// first CID `modules` keeps: a description can name several groups, and an
/// include row names its Baseline CID in its second cell. A group a cell
/// names in its text without a link (`… is part of CID 9545 Fixed Beam
/// Limiting Device Types.`) counts too.
pub fn rt_cids(
    ps3_3: &Index,
    iods: &Dataset<Iod>,
    modules: &Dataset<ModuleAttribute>,
    names: &[&str],
) -> Result<BTreeSet<String>, String> {
    let mut queue: Vec<&str> = Vec::new();
    for name in names {
        let tables: Vec<&str> = iods
            .rows
            .iter()
            .filter(|r| r.iod_name == *name)
            .map(|r| r.module_table.as_str())
            .collect();
        if tables.is_empty() {
            return Err(format!("there is no IOD named {name:?} in iods"));
        }
        queue.extend(tables);
    }
    let mut by_table: HashMap<&str, Vec<&ModuleAttribute>> = HashMap::new();
    for row in &modules.rows {
        by_table.entry(row.table.as_str()).or_default().push(row);
    }
    let mut seen = BTreeSet::new();
    let mut found = BTreeSet::new();
    while let Some(table) = queue.pop() {
        if !seen.insert(table) {
            continue;
        }
        let rows = by_table
            .get(table)
            .ok_or_else(|| format!("there is no table {table} in modules"))?;
        for row in rows {
            if row.kind == ModuleRowKind::Include {
                queue.push(&row.include);
            }
            let tr = ps3_3
                .get(&row.xml_id)
                .and_then(|para| para.ancestors().find(|n| is_docbook(n, "tr")))
                .ok_or_else(|| format!("{}: the row of {} is not found", row.key(), row.xml_id))?;
            for td in tr.children().filter(|n| is_docbook(n, "td")) {
                found.extend(cids(&td));
                found.extend(named_cids(&cell_text(&td)));
            }
        }
    }
    Ok(found)
}

/// The number of every `CID n` written in `text`, linked or not.
fn named_cids(text: &str) -> Vec<String> {
    text.match_indices("CID ")
        .filter(|(at, _)| {
            !text[..*at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
        })
        .filter_map(|(at, found)| {
            let rest = &text[at + found.len()..];
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            (end > 0).then(|| rest[..end].to_owned())
        })
        .collect()
}

/// Whether a group is extensible, from the text of its `Type:` entry:
/// `Extensible` or `Non-Extensible`, in any case.
pub fn parse_extensible(text: &str) -> Result<bool, String> {
    match text.trim().to_lowercase().as_str() {
        "extensible" => Ok(true),
        "non-extensible" => Ok(false),
        _ => Err(format!(
            "the Type {text:?} is not Extensible or Non-Extensible"
        )),
    }
}

/// The text of the `Type:` entry of a group's section, if it has one: from
/// the section's own variable list, which also gives its keyword and UID.
fn group_type(section: &Node) -> Option<String> {
    section
        .children()
        .filter(|n| is_docbook(n, "variablelist"))
        .flat_map(|list| list.children().filter(|n| is_docbook(n, "varlistentry")))
        .find(|entry| {
            entry
                .children()
                .find(|n| is_docbook(n, "term"))
                .is_some_and(|term| cell_text(&term) == "Type:")
        })
        .and_then(|entry| entry.children().find(|n| is_docbook(n, "listitem")))
        .map(|item| cell_text(&item))
}

/// The tables of a group's section, not of a section inside it.
fn own_tables<'a, 'input>(section: &Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    section
        .descendants()
        .filter(|n| is_docbook(n, "table"))
        .filter(|t| t.ancestors().find(|a| is_docbook(a, "section")) == Some(*section))
        .collect()
}

/// The column of each of [`CODE_HEADERS`] in `headers`, if it has them all.
fn code_columns(headers: &[String]) -> Option<[usize; 3]> {
    let position = |wanted: &str| {
        headers
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(wanted))
    };
    Some([
        position(CODE_HEADERS[0])?,
        position(CODE_HEADERS[1])?,
        position(CODE_HEADERS[2])?,
    ])
}

/// The rows of one context group, and the groups it includes.
struct Group {
    label: String,
    rows: Vec<ContextGroupCode>,
    includes: Vec<String>,
}

/// Reads the context group `cid` from its section `sect_CID_n`.
fn read_group(index: &Index, edition: &str, cid: &str, notes: &mut Notes) -> Result<Group, String> {
    let sect_id = format!("sect_CID_{cid}");
    let section = index
        .get(&sect_id)
        .filter(|n| is_docbook(n, "section"))
        .ok_or_else(|| format!("CID {cid}: PS3.16 has no section {sect_id}"))?;
    let title = section
        .children()
        .find(|n| is_docbook(n, "title"))
        .map(|t| cell_text(&t))
        .unwrap_or_default();
    let group = title
        .strip_prefix(&format!("CID {cid}"))
        .map(|rest| rest.trim_start_matches([' ', '-', '–']).to_owned())
        .unwrap_or(title);
    let section_label = section
        .attribute("label")
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map_or_else(|| format!("CID {cid}"), str::to_owned);
    let tables = own_tables(&section);
    let type_text = group_type(&section);
    let row = |kind, table: &str, xml_id: String| ContextGroupCode {
        kind,
        cid: cid.to_owned(),
        group: group.clone(),
        extensible: None,
        scheme: String::new(),
        value: String::new(),
        meaning: String::new(),
        include: String::new(),
        occurrence: 1,
        edition: edition.to_owned(),
        table: table.to_owned(),
        xml_id,
    };

    if tables.is_empty() {
        // A group such as CID 82, all of UCUM, lists no codes.
        let extensible = match &type_text {
            Some(text) => Some(parse_extensible(text).map_err(|e| format!("CID {cid}: {e}"))?),
            None => {
                notes.push(format!(
                    "CID {cid} lists no codes and gives no Type: kept with no Type"
                ));
                None
            }
        };
        notes.push(format!(
            "CID {cid} lists no codes: kept as one unlisted row"
        ));
        return Ok(Group {
            label: section_label.clone(),
            rows: vec![ContextGroupCode {
                extensible,
                ..row(
                    ContextGroupRowKind::Unlisted,
                    &section_label,
                    xml_id(&section).unwrap_or(&sect_id).to_owned(),
                )
            }],
            includes: Vec::new(),
        });
    }

    let extensible = Some(
        parse_extensible(
            type_text
                .as_deref()
                .ok_or_else(|| format!("CID {cid}: the section gives no Type"))?,
        )
        .map_err(|e| format!("CID {cid}: {e}"))?,
    );
    let (table, columns) = tables
        .iter()
        .find_map(|t| code_columns(&table_headers(t)).map(|c| (*t, c)))
        .ok_or_else(|| {
            format!(
                "CID {cid}: no table has the columns Coding Scheme Designator, Code Value and \
                 Code Meaning"
            )
        })?;
    let label = table_label(&table);
    let width = table_headers(&table).len();
    let mut rows = Vec::new();
    let mut includes = Vec::new();
    for (number, cells) in body_rows(&table).iter().enumerate() {
        let at = format!("table {label}, row {}", number + 1);
        // Cells past the last column are dropped only when empty.
        let read = cells.len();
        let mut cells: &[Node] = cells;
        while cells.len() > 1 && cell_text(cells.last().unwrap()).is_empty() {
            cells = &cells[..cells.len() - 1];
        }
        let first = cells.first().ok_or_else(|| format!("{at}: no cells"))?;
        let source = || first_xml_id(first).ok_or_else(|| format!("{at}: no xml:id"));
        let text = render(index, first);
        if nesting(&text).1.starts_with("Include") {
            let included = cid_link(first)
                .ok_or_else(|| format!("{at}: {text:?} includes no context group"))?;
            if cells.len() > 1 {
                return Err(format!("{at}: an include with {} cells", cells.len()));
            }
            rows.push(ContextGroupCode {
                include: included.clone(),
                ..row(ContextGroupRowKind::Include, &label, source()?)
            });
            includes.push(included);
            continue;
        }
        if cells.len() > width {
            return Err(format!(
                "{at}: {} cells for {width} columns: {text:?}",
                cells.len()
            ));
        }
        if read > width {
            notes.push(format!(
                "{at}: empty cells past its {width} columns dropped"
            ));
        }
        let [scheme, value, meaning] =
            columns.map(|c| cells.get(c).map(|n| render(index, n)).unwrap_or_default());
        if scheme.is_empty() || value.is_empty() || meaning.is_empty() {
            return Err(format!(
                "{at}: {text:?} is neither a code nor an include of a context group"
            ));
        }
        rows.push(ContextGroupCode {
            extensible,
            scheme,
            value,
            meaning,
            ..row(ContextGroupRowKind::Code, &label, source()?)
        });
    }
    for row in &mut rows {
        row.extensible = extensible;
    }
    if rows.is_empty() {
        return Err(format!("CID {cid}: table {label} has no rows"));
    }
    Ok(Group {
        label,
        rows,
        includes,
    })
}

/// The `context_groups` dataset: every row of the context groups `roots`
/// and of every group they include, group by group in the order of their
/// numbers. A group that lists no codes is one `unlisted` row; a code a
/// group lists twice is kept, numbered, and noted.
pub fn context_groups_dataset(
    ps3_16: &Index,
    edition: &str,
    roots: &BTreeSet<String>,
) -> Result<(Dataset<ContextGroupCode>, Notes), String> {
    let mut notes = Notes::new();
    let mut read: BTreeMap<u32, Group> = BTreeMap::new();
    let mut queue: Vec<String> = roots.iter().rev().cloned().collect();
    while let Some(cid) = queue.pop() {
        let number: u32 = cid
            .parse()
            .map_err(|_| format!("{cid:?} is not the number of a context group"))?;
        if read.contains_key(&number) {
            continue;
        }
        let group = read_group(ps3_16, edition, &cid, &mut notes)?;
        queue.extend(group.includes.iter().rev().cloned());
        read.insert(number, group);
    }
    let mut tables = Vec::new();
    let mut rows = Vec::new();
    for (_, mut group) in read {
        number_repeats(&mut group.rows, |r, n| r.occurrence = n, &mut notes);
        tables.push(group.label);
        rows.extend(group.rows);
    }
    let dataset = checked(Dataset {
        dataset: "context_groups".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.16".to_owned(),
        tables,
        rows,
    })?;
    Ok((dataset, notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ps3_3::tests::{attribute, include, ps3_3, table};
    use crate::ps3_3::{iods_dataset, modules_dataset};
    use roxmltree::Document;

    /// The `Type:` entry and other entries of a group's section, as PS3.16
    /// writes them.
    fn entries(kind: &str) -> String {
        let entry = |term: &str, value: &str| {
            format!(
                r#"<varlistentry><term><emphasis role="bold">{term}</emphasis></term><listitem><para xml:id="e_{}"><emphasis role="bold">{value}</emphasis></para></listitem></varlistentry>"#,
                term.trim_end_matches(':').replace(' ', "_")
            )
        };
        let kind = if kind.is_empty() {
            String::new()
        } else {
            entry("Type:", kind)
        };
        format!(
            r#"<variablelist spacing="compact">{}{kind}{}</variablelist>"#,
            entry("Keyword:", "Keyword"),
            entry("UID:", "1.2.840.10008.6.1.1"),
        )
    }

    /// A header cell.
    fn th(text: &str) -> String {
        format!(r#"<th><para><emphasis role="bold">{text}</emphasis></para></th>"#)
    }

    /// A code row, with any extra cells.
    fn code(id: &str, scheme: &str, value: &str, meaning: &str, extra: &[&str]) -> String {
        let extra: String = extra
            .iter()
            .map(|t| format!("<td><para>{t}</para></td>"))
            .collect();
        format!(
            r#"<tr><td><para xml:id="{id}">{scheme}</para></td><td><para><link linkend="DCM_{value}">{value}</link></para></td><td><para>{meaning}</para></td>{extra}</tr>"#
        )
    }

    /// An include row, by xref as PS3.16 writes it.
    fn include_cid(id: &str, cid: &str, span: usize) -> String {
        format!(
            r#"<tr><td colspan="{span}"><para xml:id="{id}"><emphasis role="italic">Include <xref linkend="sect_CID_{cid}" xrefstyle="select: labelnumber quotedtitle nopage"/></emphasis></para></td></tr>"#
        )
    }

    /// The section of one context group.
    fn group(cid: &str, title: &str, kind: &str, headers: &[&str], rows: &[String]) -> String {
        let headers: String = headers.iter().map(|h| th(h)).collect();
        format!(
            r#"<section label="CID {cid}" xml:id="sect_CID_{cid}"><title>{title}</title>{}<table label="CID {cid}" xml:id="table_CID_{cid}"><caption>{title}</caption><thead><tr>{headers}</tr></thead><tbody>{}</tbody></table></section>"#,
            entries(kind),
            rows.concat()
        )
    }

    const THREE: [&str; 3] = ["Coding Scheme Designator", "Code Value", "Code Meaning"];
    const FIVE: [&str; 5] = [
        "Coding Scheme Designator",
        "Code Value",
        "Code Meaning",
        "SNOMED-RT ID",
        "UMLS Concept Unique ID",
    ];

    /// A small PS3.16 in the shape of the real one: an extensible group
    /// with extra columns that includes two others, one of them reached only
    /// that way; a non-extensible group; a group that lists no codes; and a
    /// group nobody references.
    fn ps3_16() -> String {
        let groups = [
            group(
                "9511",
                "General External Radiotherapy Procedure Technique",
                "Extensible",
                &THREE,
                &[
                    code("c_fixed", "DCM", "130102", "Fixed Beam", &[]),
                    code("c_arc", "DCM", "130103", "Arc Beam", &["", ""]),
                ],
            ),
            group(
                "9512",
                "Specialized Radiotherapy Procedure Technique",
                "Non-extensible",
                &THREE,
                &[code("c_tbi", "DCM", "130106", "Total Body Irradiation", &[])],
            ),
            group(
                "9583",
                "RT Plan Radiotherapy Procedure Technique",
                "Extensible",
                &FIVE,
                &[include_cid("i_9511", "9511", 5), include_cid("i_9512", "9512", 3)],
            ),
            group(
                "7480",
                "Breed",
                "Non-Extensible",
                &FIVE,
                &[code("c_breed", "SCT", "1", "Some breed", &["T-1", "C1"])],
            ),
            r#"<section label="CID 82" xml:id="sect_CID_82"><title>Measurement Unit</title><para xml:id="p_ucum">Context Group ID 82 comprises the case-sensitive codes of UCUM.</para></section>"#.to_owned(),
            group("9999", "Unused", "Extensible", &THREE, &[code("c_unused", "DCM", "9", "Unused", &[])]),
        ]
        .concat();
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<book xmlns="http://docbook.org/ns/docbook" xml:id="PS3.16">
<subtitle>DICOM PS3.16 2026c - Content Mapping Resource</subtitle>
<chapter label="B" xml:id="chapter_B">{groups}</chapter>
</book>"#
        )
    }

    fn roots(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn groups_of(xml: &str, list: &[&str]) -> Result<(Dataset<ContextGroupCode>, Notes), String> {
        let doc = Document::parse(xml).unwrap();
        context_groups_dataset(&Index::new(&doc), "2026c", &roots(list))
    }

    fn keys(dataset: &Dataset<ContextGroupCode>) -> Vec<String> {
        dataset.rows.iter().map(|r| r.key()).collect()
    }

    #[test]
    fn a_referenced_group_brings_in_the_groups_it_includes() {
        let (dataset, notes) = groups_of(&ps3_16(), &["9583", "7480", "82"]).unwrap();
        assert_eq!(
            keys(&dataset),
            [
                "82|unlisted",
                "7480|SCT|1",
                "9511|DCM|130102",
                "9511|DCM|130103",
                "9512|DCM|130106",
                "9583|include:9511",
                "9583|include:9512",
            ],
            "every group in the order of its number; 9999 is not referenced"
        );
        assert_eq!(dataset.dataset, "context_groups");
        assert_eq!(dataset.part, "PS3.16");
        assert_eq!(
            dataset.tables,
            ["CID 82", "CID 7480", "CID 9511", "CID 9512", "CID 9583"]
        );
        assert_eq!(dataset.violations(), Vec::<String>::new());
        assert_eq!(
            notes,
            [
                "CID 82 lists no codes and gives no Type: kept with no Type",
                "CID 82 lists no codes: kept as one unlisted row",
                "table CID 9511, row 2: empty cells past its 3 columns dropped",
            ]
        );
    }

    #[test]
    fn each_row_carries_its_group_code_and_source() {
        let (dataset, _) = groups_of(&ps3_16(), &["9583", "82"]).unwrap();
        let fixed = dataset.rows.iter().find(|r| r.value == "130102").unwrap();
        assert_eq!(
            fixed,
            &ContextGroupCode {
                kind: ContextGroupRowKind::Code,
                cid: "9511".into(),
                group: "General External Radiotherapy Procedure Technique".into(),
                extensible: Some(true),
                scheme: "DCM".into(),
                value: "130102".into(),
                meaning: "Fixed Beam".into(),
                include: String::new(),
                occurrence: 1,
                edition: "2026c".into(),
                table: "CID 9511".into(),
                xml_id: "c_fixed".into(),
            }
        );
        let tbi = dataset.rows.iter().find(|r| r.cid == "9512").unwrap();
        assert_eq!(tbi.extensible, Some(false), "Non-extensible, in any case");
        let include = dataset
            .rows
            .iter()
            .find(|r| r.key() == "9583|include:9512")
            .unwrap();
        assert_eq!(include.kind, ContextGroupRowKind::Include);
        assert_eq!(include.xml_id, "i_9512");
        assert_eq!(include.extensible, Some(true));
        let ucum = dataset.rows.iter().find(|r| r.cid == "82").unwrap();
        assert_eq!(ucum.kind, ContextGroupRowKind::Unlisted);
        assert_eq!(ucum.group, "Measurement Unit");
        assert_eq!(ucum.table, "CID 82");
        assert_eq!(ucum.xml_id, "sect_CID_82");
        assert_eq!(ucum.extensible, None, "PS3.16 gives no Type for it");
    }

    #[test]
    fn a_code_listed_twice_is_kept_and_numbered() {
        let xml = ps3_16().replace(
            &code("c_arc", "DCM", "130103", "Arc Beam", &["", ""]),
            &code("c_arc", "DCM", "130102", "Fixed beam", &[]),
        );
        let (dataset, notes) = groups_of(&xml, &["9511"]).unwrap();
        assert_eq!(keys(&dataset), ["9511|DCM|130102", "9511|DCM|130102#2"]);
        assert_eq!(dataset.rows[1].meaning, "Fixed beam");
        assert!(
            notes.iter().any(|n| n.contains("9511|DCM|130102#2")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_group_that_is_not_in_ps3_16_fails() {
        let error = groups_of(&ps3_16(), &["1234"]).unwrap_err();
        assert!(error.contains("sect_CID_1234"), "{error}");
        let xml = ps3_16().replace(r#"linkend="sect_CID_9512""#, r#"linkend="sect_CID_9513""#);
        let error = groups_of(&xml, &["9583"]).unwrap_err();
        assert!(error.contains("sect_CID_9513"), "{error}");
    }

    #[test]
    fn a_group_with_codes_needs_its_type() {
        let xml = ps3_16().replace(&entries("Non-extensible"), &entries(""));
        let error = groups_of(&xml, &["9512"]).unwrap_err();
        assert!(
            error.contains("CID 9512: the section gives no Type"),
            "{error}"
        );
        let xml = ps3_16().replace(&entries("Non-extensible"), &entries("Sometimes"));
        let error = groups_of(&xml, &["9512"]).unwrap_err();
        assert!(error.contains("Sometimes"), "{error}");
    }

    #[test]
    fn a_table_without_the_code_columns_fails() {
        let xml = ps3_16().replace(&th("Code Value"), &th("Value"));
        let error = groups_of(&xml, &["9511"]).unwrap_err();
        assert!(
            error.contains("CID 9511: no table has the columns"),
            "{error}"
        );
    }

    #[test]
    fn a_row_that_is_neither_a_code_nor_an_include_fails() {
        let xml = ps3_16().replace(
            &code("c_tbi", "DCM", "130106", "Total Body Irradiation", &[]),
            r#"<tr><td colspan="3"><para xml:id="odd">See the note.</para></td></tr>"#,
        );
        let error = groups_of(&xml, &["9512"]).unwrap_err();
        assert!(error.contains("table CID 9512, row 1"), "{error}");
        assert!(error.contains("See the note."), "{error}");
        let xml = ps3_16().replace(
            &code("c_fixed", "DCM", "130102", "Fixed Beam", &[]),
            &code("c_fixed", "DCM", "130102", "Fixed Beam", &["", "extra"]),
        );
        let error = groups_of(&xml, &["9511"]).unwrap_err();
        assert!(error.contains("5 cells for 3 columns"), "{error}");
    }

    #[test]
    fn the_extensible_type_is_read_in_any_case() {
        assert_eq!(parse_extensible("Extensible"), Ok(true));
        assert_eq!(parse_extensible(" Non-Extensible "), Ok(false));
        assert_eq!(parse_extensible("Non-extensible"), Ok(false));
        assert!(parse_extensible("").is_err());
        assert!(parse_extensible("Non Extensible").is_err());
    }

    /// The small PS3.3 with an RT Structure Set IOD whose module includes a
    /// macro that names a context group, a description naming two groups,
    /// and an include row with a Baseline CID.
    fn rt_ps3_3() -> String {
        let olink = |cid: &str| {
            format!(
                r#"<olink targetdoc="PS3.16" targetptr="sect_CID_{cid}" xrefstyle="select: label"/>"#
            )
        };
        let iod = r#"<section label="A.19" xml:id="sect_A.19"><title>RT Structure Set IOD</title>
<table label="A.19.3-1" xml:id="table_A.19.3-1"><caption>RT Structure Set IOD Modules</caption><thead><tr><th><para>IE</para></th><th><para>Module</para></th><th><para>Reference</para></th><th><para>Usage</para></th></tr></thead><tbody>
<tr><td><para>Structure Set</para></td><td><para xml:id="ss_roi">RT ROI Observations</para></td><td><para><xref linkend="sect_C.8.8.8" xrefstyle="select: labelnumber"/></para></td><td><para>M</para></td></tr>
</tbody></table></section>"#;
        let module = format!(
            r#"<section label="C.8.8.8" xml:id="sect_C.8.8.8"><title>RT ROI Observations Module</title>{}</section>"#,
            table(
                "C.8-44",
                "RT ROI Observations Module Attributes",
                &[
                    attribute(
                        "roi_seq",
                        "RT ROI Observations Sequence",
                        "(3006,0080)",
                        "1",
                        &format!("Observations. {} or {}.", olink("7150"), olink("7151")),
                    ),
                    include("roi_inc", "&gt;", "C.8-45", ""),
                    attribute(
                        "roi_id",
                        "&gt;RT ROI Identification Code Sequence",
                        "(3006,0086)",
                        "3",
                        "Codes.",
                    ),
                    include(
                        "roi_code",
                        "&gt;&gt;",
                        "8.8-1",
                        &format!("Baseline {}.", olink("7152")),
                    ),
                ],
            )
        );
        let macro_table = table(
            "C.8-45",
            "RT ROI Observations Macro Attributes",
            &[attribute(
                "roi_type",
                "RT ROI Interpreted Type",
                "(3006,00A4)",
                "2",
                &format!(
                    "Type. See {}. Required if a code of CID 7154 Named In Text.",
                    olink("7153")
                ),
            )],
        );
        ps3_3()
            .replace(
                "</chapter>\n<chapter label=\"C\"",
                &format!("{iod}</chapter>\n<chapter label=\"C\""),
            )
            .replace(
                r#"<chapter label="C" xml:id="chapter_C">"#,
                &format!(r#"<chapter label="C" xml:id="chapter_C">{macro_table}{module}"#),
            )
            .replace(r#"Breeds."#, &format!("Breeds. {}", olink("9000")))
    }

    fn cids_of(xml: &str, names: &[&str]) -> Result<BTreeSet<String>, String> {
        let doc = Document::parse(xml).unwrap();
        let index = Index::new(&doc);
        let (iods, _) = iods_dataset(&index, "2026c")?;
        let roots: Vec<String> = iods.rows.iter().map(|r| r.module_table.clone()).collect();
        let (modules, _) = modules_dataset(&index, "2026c", &roots)?;
        rt_cids(&index, &iods, &modules, names)
    }

    #[test]
    fn the_rt_iods_reference_every_group_their_modules_and_macros_name() {
        let found = cids_of(&rt_ps3_3(), &["RT Structure Set"]).unwrap();
        assert_eq!(
            found,
            roots(&["7150", "7151", "7152", "7153", "7154"]),
            "the second CID of a cell, a Baseline CID, a CID in an included macro and one \
             named without a link"
        );
    }

    #[test]
    fn a_cid_is_read_from_text() {
        assert_eq!(
            named_cids("CID 9545 Fixed, or CID 12. ACID 3, CIDs 4, CID x"),
            ["9545", "12"]
        );
    }

    #[test]
    fn only_the_named_iods_count() {
        // RT Plan uses the Patient Module, which names CID 7480 and 9000;
        // RT Structure Set does not.
        let plan = cids_of(&rt_ps3_3(), &["RT Plan"]).unwrap();
        assert_eq!(plan, roots(&["7480", "9000"]));
        let error = cids_of(&rt_ps3_3(), &["RT Plan", "RT Nothing"]).unwrap_err();
        assert!(error.contains("RT Nothing"), "{error}");
    }

    #[test]
    fn the_rt_iods_are_named_as_iods_names_them() {
        assert_eq!(RT_IODS.len(), 9);
        assert!(RT_IODS.contains(&"RT Plan"));
        assert!(RT_IODS.contains(&"RT Ion Beams Treatment Record"));
    }
}
