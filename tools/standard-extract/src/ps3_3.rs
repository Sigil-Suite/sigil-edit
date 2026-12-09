// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The datasets drawn from PS3.3: `iods` from the IOD module tables of
//! Annex A, `modules` from the module and macro tables, `values` from the
//! value lists of those tables' attributes, `sections` from the sections
//! that hold those tables, and `descriptions` from their Attribute
//! Description cells. The text quoted from the Standard, the descriptions
//! and the IOD modules' conditions, is kept apart from the structured
//! datasets, for the crate's `text` folder.

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::Node;
use sigiledit_standard::schema::Row;
use sigiledit_standard::{
    AttributeValue, Dataset, Description, Iod, IodRowKind, ModuleAttribute, ModuleRowKind,
    QuotedText, TableSection, TagPattern, ValueKind,
};

use crate::checked;
use crate::docbook::{
    Index, Link, body_rows, cell_links, cell_text, cid, first_xml_id, include_target, is_docbook,
    nesting, render, render_blocks, resolve_section, table_headers, table_label, table_title,
    variable_lists,
};

/// What an extraction noticed without failing: rows skipped by name,
/// repeated keys, value lists it does not read. The extractor prints them.
pub type Notes = Vec<String>;

/// The rows of module and macro tables that are neither an attribute nor an
/// include of a table, and are skipped: the start of the row's text after
/// its `>` markers, and what such a row is. Any other row that is neither
/// fails the extraction.
pub const FREE_TEXT_ROWS: [(&str, &str); 7] = [
    ("Any ", "a placeholder for any attribute of a kind"),
    (
        "Optionally, all other Attributes",
        "a placeholder for any other attribute",
    ),
    (
        "Include zero or more Functional Group Macros",
        "the functional group macros an IOD names",
    ),
    (
        "Include one or more Functional Group Macros",
        "the functional group macros an IOD names",
    ),
    (
        "Include any Private Attributes",
        "a placeholder for private attributes",
    ),
    (
        "BASIC CODED ENTRY ATTRIBUTES",
        "a heading inside a macro table",
    ),
    ("ENHANCED ENCODING MODE", "a heading inside a macro table"),
];

fn lower_headers(table: &Node) -> Vec<String> {
    table_headers(table)
        .iter()
        .map(|h| h.to_lowercase())
        .collect()
}

/// Whether a table is a module or macro attribute table: its header is
/// `Attribute Name`, `Tag`, an optional `Type`, then `Attribute Description`
/// (or `Description`), in any case.
pub fn is_attribute_table(table: &Node) -> bool {
    let headers = lower_headers(table);
    let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
    matches!(
        headers.as_slice(),
        [
            "attribute name",
            "tag",
            "type",
            "attribute description" | "description"
        ] | [
            "attribute name",
            "tag",
            "attribute description" | "description"
        ]
    )
}

/// Whether a table is an IOD module table: `IE`, `Module`, `Reference`,
/// `Usage`.
pub fn is_iod_table(table: &Node) -> bool {
    table_headers(table) == ["IE", "Module", "Reference", "Usage"]
}

/// Whether a table is a functional group macro table of a multi-frame IOD:
/// `Functional Group Macro`, `Section`, `Usage`.
pub fn is_functional_group_table(table: &Node) -> bool {
    table_headers(table) == ["Functional Group Macro", "Section", "Usage"]
}

/// A tag as the `modules` dataset stores it: upper-case hex, with `x` for a
/// repeating digit.
fn stored_tag(text: &str) -> String {
    text.to_ascii_uppercase().replace('X', "x")
}

/// The usage letter of an IOD table's Usage cell and the text after it,
/// without the dash between them: `C - Required if …` is `C` and
/// `Required if …`.
pub fn parse_usage(text: &str) -> Result<(String, String), String> {
    let not_a_usage = || format!("the usage {text:?} is not M, C or U");
    let usage = match text.chars().next() {
        Some(letter @ ('M' | 'C' | 'U')) => letter.to_string(),
        _ => return Err(not_a_usage()),
    };
    let rest = &text[1..];
    // The letter stands alone: `C - Required if …`, `C Required if …`,
    // `M- May not …`, but not a word such as `Conditional`.
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(['-', '–']))
    {
        return Err(not_a_usage());
    }
    let rest = rest.trim_start();
    let condition = rest
        .strip_prefix(['-', '–'])
        .map(str::trim_start)
        .unwrap_or(rest);
    Ok((usage, condition.to_owned()))
}

/// The label of the attribute table a Reference cell of an IOD table points
/// to: the table it links to, or the first attribute table of the section
/// it links to.
fn reference_table(index: &Index, cell: &Node, row: &str) -> Result<String, String> {
    let links = cell_links(cell);
    let [Link::Xref(target)] = links.as_slice() else {
        return Err(format!("{row}: the reference does not link to one section"));
    };
    let table = if target.starts_with("table_") {
        index.table(target)?
    } else {
        resolve_section(index, target, is_attribute_table).map_err(|e| format!("{row}: {e}"))?
    };
    if !is_attribute_table(&table) {
        return Err(format!(
            "{row}: {target} is not a module or macro attribute table"
        ));
    }
    Ok(table_label(&table))
}

/// The `iods` dataset: every row of each PS3.3 Annex A IOD module table, and
/// of the functional group macro table of each multi-frame IOD, which
/// belongs to the IOD module table of its nearest enclosing section. With
/// it, the `iod_conditions` text: the text after the usage letter of each
/// row that has any, keyed by the row's key, for the `text` folder.
pub fn iods_dataset(
    index: &Index,
    edition: &str,
) -> Result<(Dataset<Iod>, Dataset<QuotedText>), String> {
    let annex = index.get("chapter_A").ok_or("PS3.3 has no Annex A")?;
    let mut rows = Vec::new();
    let mut texts = Vec::new();
    let mut tables = Vec::new();
    for table in annex.descendants().filter(|n| is_docbook(n, "table")) {
        let label = table_label(&table);
        let (iod_table, kind) = if is_iod_table(&table) {
            (table, IodRowKind::Module)
        } else if is_functional_group_table(&table) {
            (
                owning_iod_table(&table, &label)?,
                IodRowKind::FunctionalGroup,
            )
        } else {
            continue;
        };
        let iod = table_label(&iod_table);
        let title = table_title(&iod_table);
        let iod_name = title
            .strip_suffix(" IOD Modules")
            .ok_or_else(|| format!("table {iod}: the title {title:?} is not … IOD Modules"))?;
        for (number, cells) in body_rows(&table).iter().enumerate() {
            let at = format!("table {label}, row {}", number + 1);
            let (ie, module, reference, usage) = match (kind, cells.as_slice()) {
                (IodRowKind::Module, [ie, module, reference, usage]) => {
                    (render(index, ie), module, reference, usage)
                }
                (IodRowKind::FunctionalGroup, [module, reference, usage]) => {
                    (String::new(), module, reference, usage)
                }
                _ => return Err(format!("{at}: {} cells", cells.len())),
            };
            let (usage, condition) =
                parse_usage(&render(index, usage)).map_err(|e| format!("{at}: {e}"))?;
            if usage == "C" && condition.is_empty() {
                return Err(format!("{at}: a conditional module has no condition"));
            }
            let row = Iod {
                iod: iod.clone(),
                iod_name: iod_name.to_owned(),
                ie,
                module: render(index, module),
                module_table: reference_table(index, reference, &at)?,
                usage,
                kind,
                edition: edition.to_owned(),
                table: label.clone(),
                xml_id: first_xml_id(module).ok_or_else(|| format!("{at}: no xml:id"))?,
            };
            if !condition.is_empty() {
                texts.push(QuotedText {
                    key: row.key(),
                    text: condition,
                    edition: edition.to_owned(),
                    table: label.clone(),
                });
            }
            rows.push(row);
        }
        tables.push(label);
    }
    let text_tables = tables
        .iter()
        .filter(|t| texts.iter().any(|r| r.table == **t))
        .cloned()
        .collect();
    let iods = checked(Dataset {
        dataset: "iods".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3".to_owned(),
        tables,
        rows,
    })?;
    let conditions = Dataset {
        dataset: "iod_conditions".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3".to_owned(),
        tables: text_tables,
        rows: texts,
    };
    // A source with no conditions at all, as a test's may be, has an empty
    // text dataset; PS3.3 always has some.
    let conditions = if conditions.rows.is_empty() {
        conditions
    } else {
        checked(conditions)?
    };
    Ok((iods, conditions))
}

/// The `sections` dataset: the label of the nearest section that holds each
/// table of `tables` (labels, such as the tables of `modules` and `iods`),
/// in that order, with the table's `xml:id`, so a table can be cited by
/// section and linked to.
pub fn sections_dataset(
    index: &Index,
    edition: &str,
    tables: &[String],
) -> Result<Dataset<TableSection>, String> {
    let mut by_label: HashMap<String, Node> = HashMap::new();
    for table in index.doc().descendants().filter(|n| is_docbook(n, "table")) {
        by_label.entry(table_label(&table)).or_insert(table);
    }
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for label in tables {
        if !seen.insert(label) {
            continue;
        }
        let table = by_label
            .get(label)
            .ok_or_else(|| format!("there is no table {label}"))?;
        let section = table
            .ancestors()
            .find(|a| is_docbook(a, "section"))
            .and_then(|s| s.attribute("label"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("table {label} is in no labelled section"))?;
        rows.push(TableSection {
            table: label.clone(),
            section: section.to_owned(),
            edition: edition.to_owned(),
            xml_id: crate::docbook::xml_id(table)
                .ok_or_else(|| format!("table {label} has no xml:id"))?
                .to_owned(),
        });
    }
    checked(Dataset {
        dataset: "sections".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3".to_owned(),
        tables: rows.iter().map(|r| r.table.clone()).collect(),
        rows,
    })
}

/// The IOD module table a functional group macro table belongs to: the one
/// in its nearest enclosing section that has any.
fn owning_iod_table<'a, 'input>(
    table: &Node<'a, 'input>,
    label: &str,
) -> Result<Node<'a, 'input>, String> {
    for section in table.ancestors().filter(|n| is_docbook(n, "section")) {
        let candidates: Vec<Node> = section
            .descendants()
            .filter(|n| is_docbook(n, "table") && is_iod_table(n))
            .collect();
        match candidates.as_slice() {
            [] => continue,
            [one] => return Ok(*one),
            _ => {
                return Err(format!(
                    "table {label}: {} IOD module tables could own it",
                    candidates.len()
                ));
            }
        }
    }
    Err(format!("table {label}: no IOD module table owns it"))
}

/// The rows of one module or macro table, and the tables it includes.
struct ModuleTable<'a, 'input> {
    rows: Vec<ModuleAttribute>,
    includes: Vec<Node<'a, 'input>>,
}

/// The last top-level attribute of an attribute table once its includes
/// are expanded: its tag, and whether it is a sequence. `None` if the table
/// has no top-level row.
fn last_top_level(
    index: &Index,
    table: &Node,
    hops: usize,
) -> Result<Option<(String, bool)>, String> {
    if hops > 16 {
        return Err(format!(
            "table {}: includes nest more than 16 deep",
            table_label(table)
        ));
    }
    let columns = table_headers(table).len();
    for cells in body_rows(table).iter().rev() {
        let Some(first) = cells.first() else { continue };
        let rendered = render(index, first);
        let (depth, name) = nesting(&rendered);
        if depth > 0 {
            continue;
        }
        if let Some(target) = include_target(first)? {
            return last_top_level(index, &index.table(&target)?, hops + 1);
        }
        if cells.len() == columns {
            let tag = stored_tag(&cell_text(&cells[1]));
            if TagPattern::parse(&tag).is_some() {
                return Ok(Some((tag, name.contains("Sequence"))));
            }
        }
    }
    Ok(None)
}

/// Reads one module or macro table. `skipped` counts the free-text rows
/// skipped, by their pattern.
fn module_table<'a, 'input>(
    index: &Index<'a, 'input>,
    table: &Node<'a, 'input>,
    edition: &str,
    skipped: &mut BTreeMap<&'static str, usize>,
) -> Result<ModuleTable<'a, 'input>, String> {
    let label = table_label(table);
    let columns = table_headers(table).len();
    let typed = columns == 4;
    // The last attribute at each depth: its tag, and whether it is a
    // sequence that rows below it can sit in.
    let mut stack: Vec<(String, bool)> = Vec::new();
    let mut rows = Vec::new();
    let mut includes = Vec::new();
    for (number, cells) in body_rows(table).iter().enumerate() {
        let at = format!("table {label}, row {}", number + 1);
        let first = cells.first().ok_or_else(|| format!("{at}: no cells"))?;
        let rendered = render(index, first);
        let (depth, name) = nesting(&rendered);
        let xml_id = || first_xml_id(first).ok_or_else(|| format!("{at}: no xml:id"));
        let parent_path = |stack: &[(String, bool)]| -> Result<Vec<String>, String> {
            if depth > stack.len() {
                return Err(format!(
                    "{at}: {name:?} is at depth {depth}, below no sequence at depth {}",
                    depth - 1
                ));
            }
            if depth > 0 && !stack[depth - 1].1 {
                return Err(format!(
                    "{at}: {name:?} is inside {}, which is not a sequence",
                    stack[depth - 1].0
                ));
            }
            Ok(stack[..depth].iter().map(|(tag, _)| tag.clone()).collect())
        };

        if let Some(target) = include_target(first).map_err(|e| format!("{at}: {e}"))? {
            if cells.len() > 2 {
                return Err(format!("{at}: an include with {} cells", cells.len()));
            }
            let included = index.table(&target).map_err(|e| format!("{at}: {e}"))?;
            if !is_attribute_table(&included) {
                return Err(format!(
                    "{at}: includes {target}, which is not a module or macro attribute table"
                ));
            }
            let path = parent_path(&stack)?;
            stack.truncate(depth);
            // Rows after an include may go on inside the last top-level
            // sequence of the included table, as `>Referenced Waveform
            // Channels` goes on inside the Referenced SOP Sequence of
            // Table C.18.3-1 in Table C.18.5-1.
            if let Some(last) = last_top_level(index, &included, 0)? {
                stack.push(last);
            }
            rows.push(ModuleAttribute {
                kind: ModuleRowKind::Include,
                depth: depth as u32,
                path,
                tag: String::new(),
                name: name.to_owned(),
                attribute_type: String::new(),
                include: table_label(&included),
                cid: cells.iter().rev().find_map(cid).unwrap_or_default(),
                occurrence: 1,
                edition: edition.to_owned(),
                table: label.clone(),
                xml_id: xml_id()?,
            });
            includes.push(included);
            continue;
        }

        let tag = cells.get(1).map(|c| stored_tag(&cell_text(c)));
        if let Some(tag) = tag.filter(|t| cells.len() == columns && TagPattern::parse(t).is_some())
        {
            let path = parent_path(&stack)?;
            stack.truncate(depth);
            stack.push((tag.clone(), name.contains("Sequence")));
            let description = &cells[columns - 1];
            rows.push(ModuleAttribute {
                kind: ModuleRowKind::Attribute,
                depth: depth as u32,
                path,
                tag,
                name: name.to_owned(),
                attribute_type: if typed {
                    cell_text(&cells[2])
                } else {
                    String::new()
                },
                include: String::new(),
                cid: cid(description).unwrap_or_default(),
                occurrence: 1,
                edition: edition.to_owned(),
                table: label.clone(),
                xml_id: xml_id()?,
            });
            continue;
        }

        match FREE_TEXT_ROWS
            .iter()
            .find(|(start, _)| name.starts_with(start))
        {
            Some((start, _)) => *skipped.entry(start).or_default() += 1,
            None => {
                return Err(format!(
                    "{at}: {rendered:?} is neither an attribute with a tag nor an include of a table"
                ));
            }
        }
    }
    Ok(ModuleTable { rows, includes })
}

/// Numbers the rows whose key repeats one before them 2, 3 … and lists
/// each.
pub(crate) fn number_repeats<R: Row>(rows: &mut [R], set: impl Fn(&mut R, u32), notes: &mut Notes) {
    let mut seen: HashMap<String, u32> = HashMap::new();
    for row in rows.iter_mut() {
        let count = seen.entry(row.key()).or_default();
        *count += 1;
        if *count > 1 {
            set(row, *count);
            notes.push(format!("repeated key, kept as #{count}: {}", row.key()));
        }
    }
}

/// The `modules` dataset: every row of every attribute table of PS3.3 Annex
/// C, of the tables in `extra_roots` (labels, such as the module tables
/// `iods` names), and of every table those include, table by table in the
/// order of the Standard.
pub fn modules_dataset(
    index: &Index,
    edition: &str,
    extra_roots: &[String],
) -> Result<(Dataset<ModuleAttribute>, Notes), String> {
    let doc = index.doc();
    let annex = index.get("chapter_C").ok_or("PS3.3 has no Annex C")?;
    let mut by_label: HashMap<String, Node> = HashMap::new();
    for table in doc
        .descendants()
        .filter(|n| is_docbook(n, "table") && is_attribute_table(n))
    {
        if let Some(other) = by_label.insert(table_label(&table), table) {
            return Err(format!(
                "two attribute tables are labelled {}",
                table_label(&other)
            ));
        }
    }
    let mut queue: Vec<Node> = annex
        .descendants()
        .filter(|n| is_docbook(n, "table") && is_attribute_table(n))
        .collect();
    for label in extra_roots {
        queue.push(
            *by_label
                .get(label)
                .ok_or_else(|| format!("there is no attribute table {label}"))?,
        );
    }

    let mut skipped = BTreeMap::new();
    // Keyed by position in the document, so the tables come out in its
    // order.
    let mut read: BTreeMap<usize, (String, Vec<ModuleAttribute>)> = BTreeMap::new();
    while let Some(table) = queue.pop() {
        if read.contains_key(&table.id().get_usize()) {
            continue;
        }
        let parsed = module_table(index, &table, edition, &mut skipped)?;
        queue.extend(parsed.includes);
        read.insert(table.id().get_usize(), (table_label(&table), parsed.rows));
    }

    let mut notes = Notes::new();
    let mut tables = Vec::new();
    let mut rows = Vec::new();
    for (_, (label, mut table_rows)) in read {
        number_repeats(&mut table_rows, |r, n| r.occurrence = n, &mut notes);
        tables.push(label);
        rows.extend(table_rows);
    }
    for (start, count) in skipped {
        let what = FREE_TEXT_ROWS
            .iter()
            .find(|(s, _)| *s == start)
            .map_or("", |(_, what)| *what);
        notes.push(format!("skipped {count} row(s) starting {start:?}: {what}"));
    }
    let dataset = checked(Dataset {
        dataset: "modules".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3".to_owned(),
        tables,
        rows,
    })?;
    Ok((dataset, notes))
}

/// The kind and position of a value list from its title: `Enumerated
/// Values:` and `Defined Terms:` apply to every value, `… for Value n:` and
/// `Value n …:` to Value n only. `None` for any other title, such as one
/// with a condition (`Enumerated Values if …`).
pub fn value_list_kind(title: &str) -> Option<(ValueKind, u32)> {
    let title = title.trim().trim_end_matches(':').trim().to_lowercase();
    let kind = |text: &str| match text {
        "enumerated value" | "enumerated values" => Some(ValueKind::Enumerated),
        "defined term" | "defined terms" => Some(ValueKind::Defined),
        _ => None,
    };
    if let Some(found) = kind(&title) {
        return Some((found, 0));
    }
    if let Some((list, position)) = title.split_once(" for value ") {
        return Some((kind(list)?, position.parse().ok().filter(|&n| n > 0)?));
    }
    let (position, list) = title.strip_prefix("value ")?.split_once(' ')?;
    Some((kind(list)?, position.parse().ok().filter(|&n| n > 0)?))
}

/// The Attribute Description cell of an attribute row of `modules`: the
/// last cell of the table row that holds the row's `xml_id`.
fn description_cell<'a, 'input>(
    index: &Index<'a, 'input>,
    attribute: &ModuleAttribute,
) -> Result<Node<'a, 'input>, String> {
    index
        .get(&attribute.xml_id)
        .and_then(|para| para.ancestors().find(|n| is_docbook(n, "tr")))
        .and_then(|tr| tr.children().rfind(|n| is_docbook(n, "td")))
        .ok_or_else(|| {
            format!(
                "{}: the row of {} is not found",
                attribute.key(),
                attribute.xml_id
            )
        })
}

/// The `descriptions` dataset: the Attribute Description of each attribute
/// row of `modules`, as plain paragraphs (see [`render_blocks`]), keyed as
/// that row. Rows whose cell has no text are kept with no paragraphs, and
/// counted in the notes.
pub fn descriptions_dataset(
    index: &Index,
    edition: &str,
    modules: &Dataset<ModuleAttribute>,
) -> Result<(Dataset<Description>, Notes), String> {
    let mut rows = Vec::new();
    let mut empty = 0;
    for attribute in modules
        .rows
        .iter()
        .filter(|r| r.kind == ModuleRowKind::Attribute)
    {
        let cell = description_cell(index, attribute)?;
        let paragraphs = render_blocks(index, &cell);
        if paragraphs.is_empty() {
            empty += 1;
        }
        rows.push(Description {
            path: attribute
                .full_path()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            occurrence: attribute.occurrence,
            paragraphs,
            edition: edition.to_owned(),
            table: attribute.table.clone(),
            xml_id: first_xml_id(&cell).unwrap_or_else(|| attribute.xml_id.clone()),
        });
    }
    let mut notes = Notes::new();
    if empty > 0 {
        notes.push(format!(
            "{empty} attribute row(s) have an empty description"
        ));
    }
    let dataset = checked(Dataset {
        dataset: "descriptions".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3".to_owned(),
        tables: modules.tables.clone(),
        rows,
    })?;
    Ok((dataset, notes))
}

/// The `values` dataset: the enumerated values and defined terms of each
/// attribute row of `modules`, from the value lists of its description; or,
/// if it has none, of the section its description links to when that
/// section is named after the attribute (Modality links to "Modality",
/// C.7.3.1.1.1). Only a section's own lists are read, not those of its
/// subsections.
pub fn values_dataset(
    index: &Index,
    edition: &str,
    modules: &Dataset<ModuleAttribute>,
) -> Result<(Dataset<AttributeValue>, Notes), String> {
    let mut rows = Vec::new();
    let mut tables: Vec<String> = Vec::new();
    let mut ignored: BTreeMap<String, usize> = BTreeMap::new();
    for attribute in modules
        .rows
        .iter()
        .filter(|r| r.kind == ModuleRowKind::Attribute)
    {
        let at = attribute.key();
        let description = description_cell(index, attribute)?;
        let fallback = first_xml_id(&description).unwrap_or_else(|| attribute.xml_id.clone());
        let mut lists = variable_lists(&description, false);
        // A list in the description is the attribute's own, and a linked
        // section's list is read only when there is none: the CT Series
        // Module's Modality is the enumerated value CT, not every defined
        // term of the General Series section it links to.
        let has_own = lists.iter().any(|l| value_list_kind(&l.title).is_some());
        let mut followed = HashSet::new();
        for link in cell_links(&description).into_iter().filter(|_| !has_own) {
            let Link::Xref(target) = link else { continue };
            if !target.starts_with("sect_") || !followed.insert(target.clone()) {
                continue;
            }
            let Some(section) = index.get(&target) else {
                continue;
            };
            let title = section
                .children()
                .find(|n| is_docbook(n, "title"))
                .map(|t| cell_text(&t))
                .unwrap_or_default();
            if title.eq_ignore_ascii_case(&attribute.name) {
                lists.extend(variable_lists(&section, true));
            }
        }
        let path: Vec<String> = attribute
            .full_path()
            .into_iter()
            .map(str::to_owned)
            .collect();
        for list in lists {
            let Some((kind, position)) = value_list_kind(&list.title) else {
                *ignored.entry(list.title).or_default() += 1;
                continue;
            };
            for (value, xml_id) in list.entries {
                if value.is_empty() {
                    return Err(format!("{at}: an empty term in {:?}", list.title));
                }
                rows.push(AttributeValue {
                    path: path.clone(),
                    position,
                    value,
                    kind,
                    occurrence: 1,
                    edition: edition.to_owned(),
                    table: attribute.table.clone(),
                    xml_id: xml_id.unwrap_or_else(|| fallback.clone()),
                });
            }
            if tables.last() != Some(&attribute.table) {
                tables.push(attribute.table.clone());
            }
        }
    }
    let mut notes = Notes::new();
    number_repeats(&mut rows, |r, n| r.occurrence = n, &mut notes);
    for (title, count) in ignored {
        notes.push(format!(
            "value list not read ({count}): {:?}",
            if title.is_empty() {
                "(no title)"
            } else {
                &title
            }
        ));
    }
    let dataset = checked(Dataset {
        dataset: "values".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3".to_owned(),
        tables,
        rows,
    })?;
    Ok((dataset, notes))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use roxmltree::Document;

    /// An attribute row of a module table: name (with its `>` markers),
    /// tag, Type and the description cell's contents.
    pub(crate) fn attribute(
        id: &str,
        name: &str,
        tag: &str,
        kind: &str,
        description: &str,
    ) -> String {
        format!(
            r#"<tr><td><para xml:id="{id}">{name}</para></td><td><para>{tag}</para></td><td><para>{kind}</para></td><td><para xml:id="{id}_d">{description}</para></td></tr>"#
        )
    }

    /// An `Include` row, with an optional second cell.
    pub(crate) fn include(id: &str, markers: &str, target: &str, second: &str) -> String {
        let (span, second) = if second.is_empty() {
            ("4", String::new())
        } else {
            ("3", format!("<td><para>{second}</para></td>"))
        };
        format!(
            r#"<tr><td colspan="{span}"><para xml:id="{id}"><emphasis role="italic">{markers}Include <xref linkend="table_{target}" xrefstyle="select: label quotedtitle"/></emphasis></para></td>{second}</tr>"#
        )
    }

    /// A value list.
    pub(crate) fn values(title: &str, terms: &[(&str, &str)]) -> String {
        let entries: String = terms
            .iter()
            .map(|(term, id)| {
                format!(r#"<varlistentry><term>{term}</term><listitem><para xml:id="{id}"/></listitem></varlistentry>"#)
            })
            .collect();
        format!("</para><variablelist><title>{title}</title>{entries}</variablelist><para>")
    }

    /// A module or macro attribute table.
    pub(crate) fn table(label: &str, caption: &str, rows: &[String]) -> String {
        format!(
            r#"<table label="{label}" xml:id="table_{label}"><caption>{caption}</caption><thead><tr><th><para>Attribute Name</para></th><th><para>Tag</para></th><th><para>Type</para></th><th><para>Attribute Description</para></th></tr></thead><tbody>{}</tbody></table>"#,
            rows.concat()
        )
    }

    /// A row of an IOD module table without its IE cell, or of a functional
    /// group macro table.
    fn module(id: &str, name: &str, reference: &str, usage: &str) -> String {
        format!(
            r#"<td><para xml:id="{id}">{name}</para></td><td><para><xref linkend="{reference}" xrefstyle="select: labelnumber"/></para></td><td><para>{usage}</para></td></tr>"#
        )
    }

    const IOD_HEAD: &str = "<thead><tr><th><para>IE</para></th><th><para>Module</para></th><th><para>Reference</para></th><th><para>Usage</para></th></tr></thead>";

    /// A small PS3.3 in the shape of the real one: three IODs, one with
    /// functional group macros; the modules they use; and the macros those
    /// include from Sections 8 and 10.
    pub(crate) fn ps3_3() -> String {
        let annex_a = format!(
            r#"<chapter label="A" xml:id="chapter_A">
<section label="A.8" xml:id="sect_A.8"><title>Secondary Capture Image IOD</title>
<table label="A.8-1" xml:id="table_A.8-1"><caption>Secondary Capture Image IOD Modules</caption>{IOD_HEAD}<tbody>
<tr><td><para>Series</para></td>{}
</tbody></table></section>
<section label="A.20" xml:id="sect_A.20"><title>RT Plan IOD</title>
<section label="A.20.3" xml:id="sect_A.20.3"><title>RT Plan IOD Module Table</title>
<table label="A.20.3-1" xml:id="table_A.20.3-1"><caption>RT Plan IOD Modules</caption>{IOD_HEAD}<tbody>
<tr><td><para>Patient</para></td>{}
<tr><td><para>Series</para></td>{}
<tr><td rowspan="2"><para>Plan</para></td>{}
<tr>{}
</tbody></table></section></section>
<section label="A.36" xml:id="sect_A.36"><title>Enhanced MR Image IOD</title>
<section label="A.36.2" xml:id="sect_A.36.2"><title>Enhanced MR Image IOD Module Table</title>
<table label="A.36-1" xml:id="table_A.36-1"><caption>Enhanced MR Image IOD Modules</caption>{IOD_HEAD}<tbody>
<tr><td><para>Series</para></td>{}
</tbody></table>
<section label="A.36.2.1" xml:id="sect_A.36.2.1"><title>Enhanced MR Image Functional Group Macros</title>
<table label="A.36-2" xml:id="table_A.36-2"><caption>Enhanced MR Image Functional Group Macros</caption>
<thead><tr><th><para>Functional Group Macro</para></th><th><para>Section</para></th><th><para>Usage</para></th></tr></thead><tbody>
<tr>{}
</tbody></table></section></section></section>
</chapter>"#,
            module("sc_series", "General Series", "sect_C.7.3.1", "M"),
            module("rt_patient", "Patient", "sect_C.7.1.1", "M"),
            module("rt_series", "RT Series", "sect_C.8.8.1", "M"),
            module(
                "rt_beams",
                "RT Beams",
                "sect_C.8.8.14",
                r#"C - Required if <xref linkend="sect_C.8.8.14" xrefstyle="select: title"/> is wanted."#
            ),
            module("rt_approval", "Approval", "table_C.8-61", "U"),
            module("mr_series", "MR Series", "sect_C.8.13.6", "M"),
            module(
                "fg_pixel",
                "Pixel Measures",
                "sect_C.7.6.16.2.1",
                "M – May not be used as a Per-Frame Functional Group."
            ),
        );
        let annex_c = [
            format!(
                r#"<section label="C.7.1.1" xml:id="sect_C.7.1.1"><title>Patient Module</title>{}</section>"#,
                table(
                    "C.7-1",
                    "Patient Module Attributes",
                    &[
                        attribute("p_name", "Patient's Name", "(0010,0010)", "2", "Name."),
                        attribute(
                            "p_sex",
                            "Patient's Sex",
                            "(0010,0040)",
                            "2",
                            &format!("Sex.{}", values("Enumerated Values:", &[("M", "v_m"), ("F", "v_f")]))
                        ),
                        attribute("p_ref", "Referenced Patient Sequence", "(0008,1120)", "3", "A reference."),
                        include("p_ref_inc", "&gt;", "10-11", ""),
                        attribute("p_breed", "Patient Breed Code Sequence", "(0010,2293)", "2", "Breeds."),
                        include(
                            "p_breed_inc",
                            "&gt;",
                            "8.8-1",
                            r#"Baseline <olink targetdoc="PS3.16" targetptr="sect_CID_7480" xrefstyle="select: label"/> B."#
                        ),
                        r#"<tr><td><para xml:id="p_any">&gt;Any Attribute of the item</para></td><td><para>3</para></td><td/></tr>"#.to_owned(),
                    ]
                )
            ),
            format!(
                r#"<section label="C.7.3.1" xml:id="sect_C.7.3.1"><title>General Series Module</title>{}
<section label="C.7.3.1.1.1" xml:id="sect_C.7.3.1.1.1"><title>Modality</title>
<variablelist><title>Defined Terms:</title><varlistentry><term>CT</term><listitem><para xml:id="gs_ct"/></listitem></varlistentry><varlistentry><term>MR</term><listitem><para xml:id="gs_mr"/></listitem></varlistentry></variablelist>
<section label="C.7.3.1.1.1.1" xml:id="sect_C.7.3.1.1.1.1"><title>Retired</title>
<variablelist><title>Defined Terms:</title><varlistentry><term>OLD</term><listitem><para xml:id="gs_old"/></listitem></varlistentry></variablelist></section>
</section></section>"#,
                table(
                    "C.7-5a",
                    "General Series Module Attributes",
                    &[attribute(
                        "gs_modality",
                        "Modality",
                        "(0008,0060)",
                        "1",
                        r#"Device. See <xref linkend="sect_C.7.3.1.1.1" xrefstyle="select: label"/>."#
                    )]
                )
            ),
            format!(
                r#"<section label="C.7.6.16.2.1" xml:id="sect_C.7.6.16.2.1"><title>Pixel Measures Macro</title>{}</section>"#,
                table(
                    "C.7.6.16-2",
                    "Pixel Measures Macro Attributes",
                    &[
                        attribute("pm_seq", "Pixel Measures Sequence", "(0028,9110)", "1", "Pixels."),
                        attribute("pm_spacing", "&gt;Pixel Spacing", "(0028,0030)", "1C", "Spacing."),
                    ]
                )
            ),
            format!(
                r#"<section label="C.8.8.1" xml:id="sect_C.8.8.1"><title>RT Series Module</title>{}</section>"#,
                table(
                    "C.8-37",
                    "RT Series Module Attributes",
                    &[attribute(
                        "rt_modality",
                        "Modality",
                        "(0008,0060)",
                        "1",
                        &format!(
                            "Type.{}",
                            values("Enumerated Values:", &[("RTDOSE", "rt_dose_value"), ("RTPLAN", "rt_plan_value")])
                        )
                    )]
                )
            ),
            format!(
                r#"<section label="C.8.8.14" xml:id="sect_C.8.8.14"><title>RT Beams Module</title>{}</section>"#,
                table(
                    "C.8-50",
                    "RT Beams Module Attributes",
                    &[
                        attribute("b_seq", "Beam Sequence", "(300A,00B0)", "1", "Beams."),
                        attribute(
                            "b_type",
                            "&gt;Beam Type",
                            "(300A,00C4)",
                            "1",
                            &format!(
                                "Motion.{}",
                                values("Enumerated Values:", &[("STATIC", "v_static"), ("DYNAMIC", "v_dynamic")])
                            )
                        ),
                        attribute("b_cp", "&gt;Control Point Sequence", "(300A,0111)", "1", "Points."),
                        attribute("b_gantry", "&gt;&gt;Gantry Angle", "(300A,011E)", "1C", "Angle."),
                        include("b_ref", "&gt;&gt;", "10-11", ""),
                        attribute("b_number", "&gt;Beam Number", "(300A,00C0)", "1", "Number."),
                    ]
                )
            ),
            format!(
                r#"<section label="C.8.8.16" xml:id="sect_C.8.8.16"><title>Approval Module</title>{}</section>"#,
                table(
                    "C.8-61",
                    "Approval Module Attributes",
                    &[attribute("a_status", "Approval Status", "(300E,0002)", "1", "Status.")]
                )
            ),
            format!(
                r#"<section label="C.8.13.6" xml:id="sect_C.8.13.6"><title>MR Series Module</title>{}</section>"#,
                table(
                    "C.8-100",
                    "MR Series Module Attributes",
                    &[
                        attribute(
                            "mr_modality",
                            "Modality",
                            "(0008,0060)",
                            "1",
                            &format!(
                                r#"Type. See <xref linkend="sect_C.7.3.1.1.1" xrefstyle="select: label"/>.{}"#,
                                values("Enumerated Values:", &[("MR", "mr_value")])
                            )
                        ),
                        attribute(
                            "mr_type",
                            "Image Type",
                            "(0008,0008)",
                            "1",
                            &format!(
                                "Type.{}{}{}",
                                values("Enumerated Values for Value 1:", &[("ORIGINAL", "it_original"), ("DERIVED", "it_derived")]),
                                values("Value 3 Defined Terms:", &[("ANGIO", "it_angio")]),
                                values("Enumerated Values if Something is Present:", &[("ODD", "it_odd")]),
                            )
                        ),
                    ]
                )
            ),
        ]
        .concat();
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<book xmlns="http://docbook.org/ns/docbook" xml:id="PS3.3">
<subtitle>DICOM PS3.3 2026c - Information Object Definitions</subtitle>
<chapter label="8" xml:id="chapter_8"><section label="8.8" xml:id="sect_8.8"><title>Code Sequence</title>{}</section></chapter>
<chapter label="10" xml:id="chapter_10">{}</chapter>
{annex_a}
<chapter label="C" xml:id="chapter_C">{annex_c}</chapter>
</book>"#,
            table(
                "8.8-1",
                "Code Sequence Macro Attributes",
                &[
                    r#"<tr><td colspan="4"><para xml:id="cs_head">BASIC CODED ENTRY ATTRIBUTES</para></td></tr>"#.to_owned(),
                    attribute("cs_value", "Code Value", "(0008,0100)", "1C", "Code."),
                ]
            ),
            table(
                "10-11",
                "SOP Instance Reference Macro Attributes",
                &[
                    attribute("r_class", "Referenced SOP Class UID", "(0008,1150)", "1", "Class."),
                    attribute("r_instance", "Referenced SOP Instance UID", "(0008,1155)", "1", "Instance."),
                ]
            ),
        )
    }

    fn with_index<T>(xml: &str, run: impl FnOnce(&Index) -> T) -> T {
        let doc = Document::parse(xml).unwrap();
        run(&Index::new(&doc))
    }

    fn modules_of(xml: &str) -> Result<(Dataset<ModuleAttribute>, Notes), String> {
        with_index(xml, |index| modules_dataset(index, "2026c", &[]))
    }

    fn find<'a>(rows: &'a [ModuleAttribute], table: &str, tag: &str) -> &'a ModuleAttribute {
        rows.iter()
            .find(|r| r.table == table && r.tag == tag)
            .unwrap_or_else(|| panic!("{table} {tag}"))
    }

    #[test]
    fn usage_is_split_from_its_condition() {
        let split = |text| parse_usage(text).unwrap();
        assert_eq!(split("M"), ("M".into(), String::new()));
        assert_eq!(
            split("C - Required if X is present."),
            ("C".into(), "Required if X is present.".into())
        );
        assert_eq!(
            split("C – Required if X."),
            ("C".into(), "Required if X.".into())
        );
        assert_eq!(
            split("C Required if X."),
            ("C".into(), "Required if X.".into())
        );
        assert_eq!(
            split("M- May not be shared."),
            ("M".into(), "May not be shared.".into())
        );
        assert_eq!(split("U - See note 2."), ("U".into(), "See note 2.".into()));
        for bad in ["", "X", "Conditional", "c - lower case"] {
            assert!(parse_usage(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn iods_list_each_module_with_its_usage_and_condition() {
        let (iods, conditions) =
            with_index(&ps3_3(), |index| iods_dataset(index, "2026c")).unwrap();
        assert_eq!(iods.tables, ["A.8-1", "A.20.3-1", "A.36-1", "A.36-2"]);
        let plan: Vec<&Iod> = iods.rows.iter().filter(|r| r.iod == "A.20.3-1").collect();
        let modules: Vec<(&str, &str, &str)> = plan
            .iter()
            .map(|r| (r.ie.as_str(), r.module.as_str(), r.module_table.as_str()))
            .collect();
        assert_eq!(
            modules,
            [
                ("Patient", "Patient", "C.7-1"),
                ("Series", "RT Series", "C.8-37"),
                ("Plan", "RT Beams", "C.8-50"),
                ("Plan", "Approval", "C.8-61"),
            ],
            "the Plan IE spans two rows; Approval links to its table directly"
        );
        let beams = plan[2];
        assert_eq!(beams.iod_name, "RT Plan");
        assert_eq!(beams.usage, "C");
        assert_eq!(beams.kind, IodRowKind::Module);
        assert_eq!(beams.table, "A.20.3-1");
        assert_eq!(beams.xml_id, "rt_beams");
        assert_eq!(plan[3].usage, "U");
        // The condition is quoted text, kept apart, keyed by the row.
        let condition = |key: &str| {
            conditions
                .rows
                .iter()
                .find(|r| r.key == key)
                .map(|r| r.text.as_str())
        };
        assert_eq!(
            condition(&beams.key()),
            Some("Required if RT Beams Module is wanted.")
        );
        assert_eq!(condition(&plan[3].key()), None, "U with nothing after it");
        assert_eq!(conditions.dataset, "iod_conditions");
        assert_eq!(conditions.violations(), Vec::<String>::new());
        let json = crate::dataset_json(&iods).unwrap();
        assert!(!json.contains("\"condition\""), "no condition in iods");
        assert!(!json.contains("Required if"), "no quoted text in iods");
    }

    #[test]
    fn sections_name_the_section_that_holds_each_table() {
        let tables = vec![
            "C.8-50".to_owned(),
            "A.20.3-1".to_owned(),
            "C.8-50".to_owned(),
        ];
        let sections =
            with_index(&ps3_3(), |index| sections_dataset(index, "2026c", &tables)).unwrap();
        assert_eq!(sections.dataset, "sections");
        let found: Vec<(&str, &str, &str)> = sections
            .rows
            .iter()
            .map(|r| (r.table.as_str(), r.section.as_str(), r.xml_id.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("C.8-50", "C.8.8.14", "table_C.8-50"),
                ("A.20.3-1", "A.20.3", "table_A.20.3-1"),
            ],
            "each table once, in the order given"
        );
        let error = with_index(&ps3_3(), |index| {
            sections_dataset(index, "2026c", &["Z.1-1".to_owned()])
        })
        .unwrap_err();
        assert!(error.contains("no table Z.1-1"), "{error}");
    }

    #[test]
    fn functional_group_macros_belong_to_their_iod() {
        let (iods, conditions) =
            with_index(&ps3_3(), |index| iods_dataset(index, "2026c")).unwrap();
        let group = iods
            .rows
            .iter()
            .find(|r| r.kind == IodRowKind::FunctionalGroup)
            .unwrap();
        assert_eq!(group.iod, "A.36-1");
        assert_eq!(group.iod_name, "Enhanced MR Image");
        assert_eq!(group.table, "A.36-2");
        assert_eq!(group.ie, "");
        assert_eq!(group.module, "Pixel Measures");
        assert_eq!(group.module_table, "C.7.6.16-2");
        assert_eq!(group.usage, "M");
        let restriction = conditions
            .rows
            .iter()
            .find(|r| r.key == group.key())
            .unwrap();
        assert_eq!(
            restriction.text,
            "May not be used as a Per-Frame Functional Group."
        );
        assert_eq!(restriction.table, "A.36-2");
    }

    #[test]
    fn a_reference_that_resolves_to_no_attribute_table_fails() {
        let xml = ps3_3().replace(r#"linkend="sect_C.8.8.1""#, r#"linkend="sect_C.7.3.1.1.1""#);
        let error = with_index(&xml, |index| iods_dataset(index, "2026c")).unwrap_err();
        assert!(error.contains("table A.20.3-1, row 2"), "{error}");
        assert!(error.contains("sect_C.7.3.1.1.1"), "{error}");
    }

    #[test]
    fn an_unknown_usage_fails() {
        let xml = ps3_3().replace("<para>U</para>", "<para>Optional</para>");
        let error = with_index(&xml, |index| iods_dataset(index, "2026c")).unwrap_err();
        assert!(error.contains("Optional"), "{error}");
    }

    #[test]
    fn module_rows_carry_their_path_depth_and_type() {
        let (modules, _) = modules_of(&ps3_3()).unwrap();
        let gantry = find(&modules.rows, "C.8-50", "(300A,011E)");
        assert_eq!(
            gantry,
            &ModuleAttribute {
                kind: ModuleRowKind::Attribute,
                depth: 2,
                path: vec!["(300A,00B0)".into(), "(300A,0111)".into()],
                tag: "(300A,011E)".into(),
                name: "Gantry Angle".into(),
                attribute_type: "1C".into(),
                include: String::new(),
                cid: String::new(),
                occurrence: 1,
                edition: "2026c".into(),
                table: "C.8-50".into(),
                xml_id: "b_gantry".into(),
            }
        );
        assert_eq!(gantry.key(), "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)");
        let number = find(&modules.rows, "C.8-50", "(300A,00C0)");
        assert_eq!(
            number.path,
            ["(300A,00B0)"],
            "back up a level after the include"
        );
        assert_eq!(
            find(&modules.rows, "C.7-1", "(0010,0010)").attribute_type,
            "2"
        );
    }

    #[test]
    fn an_include_is_a_row_inside_its_sequence_with_its_baseline_cid() {
        let (modules, _) = modules_of(&ps3_3()).unwrap();
        let breed = modules
            .rows
            .iter()
            .find(|r| r.xml_id == "p_breed_inc")
            .unwrap();
        assert_eq!(breed.kind, ModuleRowKind::Include);
        assert_eq!(breed.depth, 1);
        assert_eq!(breed.path, ["(0010,2293)"]);
        assert_eq!(breed.include, "8.8-1");
        assert_eq!(breed.cid, "7480");
        assert_eq!(breed.tag, "");
        assert_eq!(breed.attribute_type, "");
        assert_eq!(
            breed.name,
            "Include Table 8.8-1 “Code Sequence Macro Attributes”"
        );
        assert_eq!(breed.key(), "C.7-1|(0010,2293)|include:8.8-1");
        let nested = modules.rows.iter().find(|r| r.xml_id == "b_ref").unwrap();
        assert_eq!(nested.path, ["(300A,00B0)", "(300A,0111)"]);
        assert_eq!(nested.cid, "");
    }

    #[test]
    fn included_tables_outside_annex_c_are_read_in_document_order() {
        let (modules, notes) = modules_of(&ps3_3()).unwrap();
        assert_eq!(
            modules.tables,
            [
                "8.8-1",
                "10-11",
                "C.7-1",
                "C.7-5a",
                "C.7.6.16-2",
                "C.8-37",
                "C.8-50",
                "C.8-61",
                "C.8-100",
            ]
        );
        assert_eq!(modules.part, "PS3.3");
        assert_eq!(
            notes,
            [
                r#"skipped 1 row(s) starting "Any ": a placeholder for any attribute of a kind"#,
                r#"skipped 1 row(s) starting "BASIC CODED ENTRY ATTRIBUTES": a heading inside a macro table"#,
            ]
        );
        let tables_in_rows: Vec<&str> = modules.rows.iter().map(|r| r.table.as_str()).collect();
        assert!(tables_in_rows.is_sorted_by_key(|t| modules.tables.iter().position(|x| x == t)));
    }

    #[test]
    fn extra_roots_bring_in_tables_outside_annex_c() {
        let xml = ps3_3().replace(
            "</chapter>\n<chapter label=\"10\"",
            &format!(
                "{}</chapter>\n<chapter label=\"10\"",
                table(
                    "8.9-1",
                    "Other Macro Attributes",
                    &[attribute("o", "Other", "(0008,0001)", "3", "")]
                )
            ),
        );
        let (modules, _) = with_index(&xml, |index| {
            modules_dataset(index, "2026c", &["8.9-1".to_owned()])
        })
        .unwrap();
        assert!(modules.tables.contains(&"8.9-1".to_owned()));
        let error = with_index(&xml, |index| {
            modules_dataset(index, "2026c", &["8.9-9".to_owned()])
        })
        .unwrap_err();
        assert!(error.contains("8.9-9"), "{error}");
    }

    #[test]
    fn a_repeated_row_is_kept_and_numbered() {
        let gantry = attribute(
            "b_gantry",
            "&gt;&gt;Gantry Angle",
            "(300A,011E)",
            "1C",
            "Angle.",
        );
        let again = attribute(
            "b_gantry2",
            "&gt;&gt;Gantry Angle",
            "(300A,011E)",
            "3",
            "Again.",
        );
        let xml = ps3_3().replace(&gantry, &format!("{gantry}{again}"));
        let (modules, notes) = modules_of(&xml).unwrap();
        let second = modules
            .rows
            .iter()
            .find(|r| r.xml_id == "b_gantry2")
            .unwrap();
        assert_eq!(second.occurrence, 2);
        assert_eq!(second.key(), "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)#2");
        assert!(notes.iter().any(|n| n.contains("#2")), "{notes:?}");
    }

    #[test]
    fn a_jump_of_more_than_one_level_fails() {
        let xml = ps3_3().replace("&gt;&gt;Gantry Angle", "&gt;&gt;&gt;Gantry Angle");
        let error = modules_of(&xml).unwrap_err();
        assert!(error.contains("table C.8-50, row 4"), "{error}");
        assert!(error.contains("below no sequence"), "{error}");
    }

    #[test]
    fn a_row_inside_an_attribute_that_is_not_a_sequence_fails() {
        let xml = ps3_3().replace("Pixel Measures Sequence", "Pixel Measures");
        let error = modules_of(&xml).unwrap_err();
        assert!(error.contains("not a sequence"), "{error}");
    }

    #[test]
    fn an_include_of_a_missing_or_wrong_table_fails() {
        let missing = ps3_3().replace(r#"linkend="table_10-11""#, r#"linkend="table_10-99""#);
        let error = modules_of(&missing).unwrap_err();
        assert!(error.contains("table_10-99"), "{error}");
        let iod_table = ps3_3().replace(r#"linkend="table_10-11""#, r#"linkend="table_A.8-1""#);
        let error = modules_of(&iod_table).unwrap_err();
        assert!(
            error.contains("not a module or macro attribute table"),
            "{error}"
        );
    }

    #[test]
    fn an_unknown_free_text_row_fails() {
        let xml = ps3_3().replace("&gt;Any Attribute of the item", "&gt;Something else");
        let error = modules_of(&xml).unwrap_err();
        assert!(error.contains("table C.7-1, row 7"), "{error}");
        assert!(error.contains("Something else"), "{error}");
    }

    #[test]
    fn rows_after_an_include_may_go_on_inside_its_last_sequence() {
        let waveform = [
            table(
                "C.18.3-1",
                "Referenced Instances Macro Attributes",
                &[
                    attribute(
                        "ri_seq",
                        "Referenced SOP Sequence",
                        "(0008,1199)",
                        "1",
                        "Refs.",
                    ),
                    include("ri_inc", "&gt;", "10-11", ""),
                ],
            ),
            table(
                "C.18.5-1",
                "Waveform Reference Macro Attributes",
                &[
                    include("wr_inc", "", "C.18.3-1", ""),
                    attribute(
                        "wr_channels",
                        "&gt;Referenced Waveform Channels",
                        "(0040,A0B0)",
                        "1C",
                        "Channels.",
                    ),
                ],
            ),
        ]
        .concat();
        let xml = ps3_3().replace(
            r#"<chapter label="C" xml:id="chapter_C">"#,
            &format!(r#"<chapter label="C" xml:id="chapter_C">{waveform}"#),
        );
        let (modules, _) = modules_of(&xml).unwrap();
        let channels = find(&modules.rows, "C.18.5-1", "(0040,A0B0)");
        assert_eq!(channels.path, ["(0008,1199)"]);
    }

    #[test]
    fn value_list_titles_give_kind_and_position() {
        use ValueKind::{Defined, Enumerated};
        assert_eq!(value_list_kind("Enumerated Values:"), Some((Enumerated, 0)));
        assert_eq!(value_list_kind("Enumerated values:"), Some((Enumerated, 0)));
        assert_eq!(value_list_kind("Enumerated Value:"), Some((Enumerated, 0)));
        assert_eq!(value_list_kind("Defined Terms"), Some((Defined, 0)));
        assert_eq!(
            value_list_kind("Defined Terms for Value 3:"),
            Some((Defined, 3))
        );
        assert_eq!(
            value_list_kind("Value 2 Enumerated Values:"),
            Some((Enumerated, 2))
        );
        for other in [
            "Retired Defined Terms:",
            "Enumerated Values if Bits Stored = 8:",
            "Defined Terms for CT:",
            "Enumerated Values for Value 0:",
            "Recommended text:",
            "",
        ] {
            assert_eq!(value_list_kind(other), None, "{other}");
        }
    }

    fn values_of(xml: &str) -> (Dataset<AttributeValue>, Notes) {
        with_index(xml, |index| {
            let (modules, _) = modules_dataset(index, "2026c", &[])?;
            values_dataset(index, "2026c", &modules)
        })
        .unwrap()
    }

    fn listed(
        values: &Dataset<AttributeValue>,
        table: &str,
        tag: &str,
    ) -> Vec<(u32, String, ValueKind, String)> {
        values
            .rows
            .iter()
            .filter(|v| v.table == table && v.path.last().map(String::as_str) == Some(tag))
            .map(|v| (v.position, v.value.clone(), v.kind, v.xml_id.clone()))
            .collect()
    }

    #[test]
    fn enumerated_values_and_defined_terms_are_read_per_attribute() {
        let (values, notes) = values_of(&ps3_3());
        assert_eq!(
            listed(&values, "C.8-50", "(300A,00C4)"),
            [
                (0, "STATIC".into(), ValueKind::Enumerated, "v_static".into()),
                (
                    0,
                    "DYNAMIC".into(),
                    ValueKind::Enumerated,
                    "v_dynamic".into()
                ),
            ]
        );
        let beam_type = values.rows.iter().find(|v| v.value == "STATIC").unwrap();
        assert_eq!(beam_type.path, ["(300A,00B0)", "(300A,00C4)"]);
        assert_eq!(beam_type.key(), "C.8-50|(300A,00B0)/(300A,00C4)|0|STATIC");
        assert_eq!(
            listed(&values, "C.8-100", "(0008,0008)"),
            [
                (
                    1,
                    "ORIGINAL".into(),
                    ValueKind::Enumerated,
                    "it_original".into()
                ),
                (
                    1,
                    "DERIVED".into(),
                    ValueKind::Enumerated,
                    "it_derived".into()
                ),
                (3, "ANGIO".into(), ValueKind::Defined, "it_angio".into()),
            ],
            "a list with a condition is not read"
        );
        assert_eq!(
            notes,
            [r#"value list not read (1): "Enumerated Values if Something is Present:""#]
        );
        assert_eq!(
            values.tables,
            ["C.7-1", "C.7-5a", "C.8-37", "C.8-50", "C.8-100"]
        );
    }

    #[test]
    fn a_section_named_after_the_attribute_gives_its_values_when_the_row_has_none() {
        let (values, _) = values_of(&ps3_3());
        assert_eq!(
            listed(&values, "C.7-5a", "(0008,0060)"),
            [
                (0, "CT".into(), ValueKind::Defined, "gs_ct".into()),
                (0, "MR".into(), ValueKind::Defined, "gs_mr".into()),
            ],
            "the section's own list, not its subsection's"
        );
        assert_eq!(
            listed(&values, "C.8-100", "(0008,0060)"),
            [(0, "MR".into(), ValueKind::Enumerated, "mr_value".into())],
            "the row's own list wins over the section it links to"
        );
    }

    #[test]
    fn a_repeated_value_is_kept_and_numbered() {
        let xml = ps3_3().replace(r#"<term>DYNAMIC</term>"#, r#"<term>STATIC</term>"#);
        let (values, notes) = values_of(&xml);
        let repeated: Vec<u32> = values
            .rows
            .iter()
            .filter(|v| v.value == "STATIC")
            .map(|v| v.occurrence)
            .collect();
        assert_eq!(repeated, [1, 2]);
        assert_eq!(notes.len(), 2, "{notes:?}");
    }

    fn descriptions_of(xml: &str) -> (Dataset<ModuleAttribute>, Dataset<Description>, Notes) {
        with_index(xml, |index| {
            let (modules, _) = modules_dataset(index, "2026c", &[])?;
            let (descriptions, notes) = descriptions_dataset(index, "2026c", &modules)?;
            Ok::<_, String>((modules, descriptions, notes))
        })
        .unwrap()
    }

    #[test]
    fn each_attribute_row_has_one_description_under_its_key() {
        let (modules, descriptions, notes) = descriptions_of(&ps3_3());
        let attribute_keys: Vec<String> = modules
            .rows
            .iter()
            .filter(|r| r.kind == ModuleRowKind::Attribute)
            .map(|r| r.key())
            .collect();
        let keys: Vec<String> = descriptions.rows.iter().map(|r| r.key()).collect();
        assert_eq!(keys, attribute_keys);
        assert_eq!(descriptions.dataset, "descriptions");
        assert_eq!(descriptions.part, "PS3.3");
        assert_eq!(descriptions.tables, modules.tables);
        assert_eq!(notes, Vec::<String>::new());
        let gantry = descriptions
            .rows
            .iter()
            .find(|r| r.key() == "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)")
            .unwrap();
        assert_eq!(
            gantry,
            &Description {
                path: vec![
                    "(300A,00B0)".into(),
                    "(300A,0111)".into(),
                    "(300A,011E)".into()
                ],
                occurrence: 1,
                paragraphs: vec!["Angle.".into()],
                edition: "2026c".into(),
                table: "C.8-50".into(),
                xml_id: "b_gantry_d".into(),
            }
        );
    }

    #[test]
    fn a_description_keeps_value_lists_and_cross_references_as_text() {
        let (_, descriptions, _) = descriptions_of(&ps3_3());
        let find = |table: &str, tag: &str| {
            descriptions
                .rows
                .iter()
                .find(|r| r.table == table && r.path.last().map(String::as_str) == Some(tag))
                .unwrap()
                .paragraphs
                .clone()
        };
        assert_eq!(
            find("C.8-50", "(300A,00C4)"),
            ["Motion.", "Enumerated Values:", "STATIC", "DYNAMIC"]
        );
        assert_eq!(
            find("C.7-5a", "(0008,0060)"),
            ["Device. See Section C.7.3.1.1.1."]
        );
    }

    #[test]
    fn a_repeated_row_s_description_is_numbered_as_its_modules_row() {
        let gantry = attribute(
            "b_gantry",
            "&gt;&gt;Gantry Angle",
            "(300A,011E)",
            "1C",
            "Angle.",
        );
        let again = attribute(
            "b_gantry2",
            "&gt;&gt;Gantry Angle",
            "(300A,011E)",
            "3",
            "Again.",
        );
        let xml = ps3_3().replace(&gantry, &format!("{gantry}{again}"));
        let (_, descriptions, _) = descriptions_of(&xml);
        let second = descriptions
            .rows
            .iter()
            .find(|r| r.xml_id == "b_gantry2_d")
            .unwrap();
        assert_eq!(second.occurrence, 2);
        assert_eq!(second.key(), "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)#2");
        assert_eq!(second.paragraphs, ["Again."]);
    }

    #[test]
    fn an_empty_description_is_kept_noted_and_sourced_to_its_row() {
        let xml = ps3_3().replace(
            r#"<td><para xml:id="b_number_d">Number.</para></td>"#,
            "<td/>",
        );
        let (_, descriptions, notes) = descriptions_of(&xml);
        let number = descriptions
            .rows
            .iter()
            .find(|r| r.path.last().map(String::as_str) == Some("(300A,00C0)"))
            .unwrap();
        assert_eq!(number.paragraphs, Vec::<String>::new());
        assert_eq!(number.xml_id, "b_number", "the attribute's own xml:id");
        assert_eq!(notes, ["1 attribute row(s) have an empty description"]);
    }

    #[test]
    fn each_dataset_reads_back_from_its_file() {
        with_index(&ps3_3(), |index| {
            let (iods, _) = iods_dataset(index, "2026c").unwrap();
            let (modules, _) = modules_dataset(index, "2026c", &[]).unwrap();
            let (values, _) = values_dataset(index, "2026c", &modules).unwrap();
            let (descriptions, _) = descriptions_dataset(index, "2026c", &modules).unwrap();
            assert_eq!(descriptions.violations(), Vec::<String>::new());
            let json = crate::dataset_json(&descriptions).unwrap();
            assert_eq!(
                serde_json::from_str::<Dataset<Description>>(&json).unwrap(),
                descriptions
            );
            assert_eq!(iods.violations(), Vec::<String>::new());
            assert_eq!(modules.violations(), Vec::<String>::new());
            assert_eq!(values.violations(), Vec::<String>::new());
            let json = crate::dataset_json(&iods).unwrap();
            assert_eq!(serde_json::from_str::<Dataset<Iod>>(&json).unwrap(), iods);
            let json = crate::dataset_json(&modules).unwrap();
            assert_eq!(
                serde_json::from_str::<Dataset<ModuleAttribute>>(&json).unwrap(),
                modules
            );
            let json = crate::dataset_json(&values).unwrap();
            assert_eq!(
                serde_json::from_str::<Dataset<AttributeValue>>(&json).unwrap(),
                values
            );
        });
    }

    /// The value lists of the bundled descriptions that `values` does not
    /// read, because their title is not one [`value_list_kind`] accepts:
    /// lists with a condition ("Enumerated Values if …", "… when …") or
    /// with another qualifier ("Defined Terms for CT"). Their terms are not
    /// in `values`; this count, and the data README, keep the gap visible.
    /// Lists in sections a description links to are not in the bundled
    /// data; `extract` prints those. The descriptions are quoted text, so
    /// this runs only with the `standard-text` feature.
    #[cfg(feature = "standard-text")]
    #[test]
    fn the_value_lists_values_does_not_read_are_counted() {
        let mut skipped: Vec<(String, &str)> = Vec::new();
        for description in sigiledit_standard::descriptions() {
            for paragraph in &description.paragraphs {
                let title = paragraph.trim();
                let lower = title.to_lowercase();
                let is_list = title.ends_with(':')
                    && (lower.starts_with("enumerated value") || lower.starts_with("defined term"));
                if is_list && value_list_kind(title).is_none() {
                    skipped.push((description.key(), title));
                }
            }
        }
        let rows: HashSet<&str> = skipped.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            (skipped.len(), rows.len()),
            (28, 13),
            "lists and attribute rows: {skipped:#?}"
        );
        assert!(skipped.contains(&(
            "C.13-5|(2020,0110)/(0028,0100)".to_owned(),
            "Enumerated Values if Bits Stored = 8:"
        )));
        assert!(
            skipped
                .iter()
                .any(|(_, title)| *title == "Defined Terms for CT:")
        );
    }
}
