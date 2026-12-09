// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `worklist_1c2c` dataset: every 1C and 2C attribute of the IODs whose
//! conditions are hand-coded, at each place it can be. Its condition text is
//! the attribute's description, which is quoted from the Standard and kept
//! in the `text` folder, found through the row's `xml_id`; the worklist
//! holds none. It is built from the `iods`, `modules` and `descriptions`
//! datasets of the same run, so PS3.3 is not read again.

use std::collections::{BTreeMap, HashMap};

use sigiledit_standard::schema::{CONDITIONAL_TYPES, Row};
use sigiledit_standard::{
    Dataset, Description, Iod, ModuleAttribute, ModuleIndex, ModuleRowKind, WorklistRow,
};

use crate::checked;

/// The worklist of the IODs named `names`, as `iods` writes them, and the
/// number of its rows for each name.
///
/// Each module and functional group macro of each IOD is expanded, and each
/// attribute of Type 1C or 2C is a row. It fails, rather than leave a row
/// out or without condition text, when a name is not an IOD of `iods`, a
/// module does not expand, or an attribute has no description to find its
/// condition in.
pub fn worklist_dataset(
    edition: &str,
    iods: &Dataset<Iod>,
    modules: &Dataset<ModuleAttribute>,
    descriptions: &Dataset<Description>,
    names: &[&str],
) -> Result<(Dataset<WorklistRow>, BTreeMap<String, usize>), String> {
    let index = ModuleIndex::new(&modules.rows);
    let text: HashMap<String, &Description> =
        descriptions.rows.iter().map(|d| (d.key(), d)).collect();
    let mut rows = Vec::new();
    let mut counts = BTreeMap::new();
    for name in names {
        let modules_of: Vec<&Iod> = iods.rows.iter().filter(|r| r.iod_name == *name).collect();
        if modules_of.is_empty() {
            return Err(format!("there is no IOD named {name:?} in iods"));
        }
        let before = rows.len();
        for iod in modules_of {
            let locations = index.expand(&iod.module_table).ok_or_else(|| {
                format!(
                    "{}: the module {} does not expand",
                    iod.iod, iod.module_table
                )
            })?;
            for location in locations {
                let row = location.row;
                if !is_conditional(row) {
                    continue;
                }
                text.get(&row.key()).ok_or_else(|| {
                    format!(
                        "{}: the 1C/2C attribute {} has no description",
                        iod.iod,
                        row.key()
                    )
                })?;
                rows.push(WorklistRow {
                    iod: iod.iod.clone(),
                    iod_name: iod.iod_name.clone(),
                    module: iod.module_table.clone(),
                    kind: iod.kind,
                    path: location
                        .full_path()
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    attribute_type: row.attribute_type.clone(),
                    occurrence: row.occurrence,
                    edition: edition.to_owned(),
                    table: row.table.clone(),
                    xml_id: row.xml_id.clone(),
                });
            }
        }
        counts.insert((*name).to_owned(), rows.len() - before);
    }
    // The tables that define the rows, in the order of `modules`.
    let tables = modules
        .tables
        .iter()
        .filter(|t| rows.iter().any(|r| r.table == **t))
        .cloned()
        .collect();
    let dataset = checked(Dataset {
        dataset: "worklist_1c2c".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.3".to_owned(),
        tables,
        rows,
    })?;
    Ok((dataset, counts))
}

/// Whether `row` is an attribute row of Type 1C or 2C.
pub fn is_conditional(row: &ModuleAttribute) -> bool {
    row.kind == ModuleRowKind::Attribute && CONDITIONAL_TYPES.contains(&row.attribute_type.as_str())
}

#[cfg(test)]
mod tests {
    use sigiledit_standard::IodRowKind;

    use super::*;

    fn dataset<R>(name: &str, tables: &[&str], rows: Vec<R>) -> Dataset<R> {
        Dataset {
            dataset: name.into(),
            edition: "2026c".into(),
            part: "PS3.3".into(),
            tables: tables.iter().map(|t| t.to_string()).collect(),
            rows,
        }
    }

    fn iod(name: &str, table: &str, module: &str, kind: IodRowKind) -> Iod {
        let functional = kind == IodRowKind::FunctionalGroup;
        Iod {
            iod: table.into(),
            iod_name: name.into(),
            ie: if functional { "" } else { "Plan" }.into(),
            module: "Module".into(),
            module_table: module.into(),
            usage: "M".into(),
            kind,
            edition: "2026c".into(),
            table: if functional { "A.9-2" } else { table }.into(),
            xml_id: "para_iod".into(),
        }
    }

    fn row(table: &str, path: &[&str], tag: &str, attribute_type: &str) -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Attribute,
            depth: path.len() as u32,
            path: path.iter().map(|t| t.to_string()).collect(),
            tag: tag.into(),
            name: "Name".into(),
            attribute_type: attribute_type.into(),
            include: String::new(),
            cid: String::new(),
            occurrence: 1,
            edition: "2026c".into(),
            table: table.into(),
            xml_id: format!("para_{}_{}", table.replace('.', "_"), &tag[1..5]),
        }
    }

    fn include(table: &str, path: &[&str], target: &str) -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Include,
            tag: String::new(),
            attribute_type: String::new(),
            include: target.into(),
            ..row(table, path, "(0000,0000)", "")
        }
    }

    /// A module with a 1C attribute, a Type 1 one and a sequence that
    /// includes a macro with a 2C attribute, and a functional group macro
    /// with a 1C attribute in a sequence.
    fn modules() -> Dataset<ModuleAttribute> {
        dataset(
            "modules",
            &["C.1-1", "10-1", "C.2-1"],
            vec![
                row("C.1-1", &[], "(300A,000C)", "1"),
                row("C.1-1", &[], "(300C,0060)", "1C"),
                row("C.1-1", &[], "(300A,00B0)", "3"),
                include("C.1-1", &["(300A,00B0)"], "10-1"),
                row("10-1", &[], "(0008,0100)", "1"),
                row("10-1", &[], "(0008,0103)", "2C"),
                row("C.2-1", &[], "(0028,9110)", "1"),
                row("C.2-1", &["(0028,9110)"], "(0028,0030)", "1C"),
            ],
        )
    }

    fn descriptions(modules: &Dataset<ModuleAttribute>) -> Dataset<Description> {
        let rows = modules
            .rows
            .iter()
            .filter(|r| r.kind == ModuleRowKind::Attribute)
            .map(|r| Description {
                path: r.full_path().into_iter().map(str::to_owned).collect(),
                occurrence: r.occurrence,
                paragraphs: vec![format!("Required if {} applies.", r.tag)],
                edition: "2026c".into(),
                table: r.table.clone(),
                xml_id: "para_text".into(),
            })
            .collect();
        dataset("descriptions", &["C.1-1", "10-1", "C.2-1"], rows)
    }

    fn iods() -> Dataset<Iod> {
        dataset(
            "iods",
            &["A.1-1", "A.9-1", "A.9-2"],
            vec![
                iod("Plan", "A.1-1", "C.1-1", IodRowKind::Module),
                iod("Image", "A.9-1", "C.1-1", IodRowKind::Module),
                iod("Image", "A.9-1", "C.2-1", IodRowKind::FunctionalGroup),
                iod("Other", "A.8-1", "C.2-1", IodRowKind::Module),
            ],
        )
    }

    #[test]
    fn the_worklist_takes_the_1c_and_2c_rows_of_each_named_iod() {
        let modules = modules();
        let (worklist, counts) = worklist_dataset(
            "2026c",
            &iods(),
            &modules,
            &descriptions(&modules),
            &["Plan", "Image"],
        )
        .unwrap();
        let keys: Vec<String> = worklist.rows.iter().map(Row::key).collect();
        assert_eq!(
            keys,
            [
                "A.1-1|C.1-1|(300C,0060)",
                "A.1-1|C.1-1|(300A,00B0)/(0008,0103)",
                "A.9-1|C.1-1|(300C,0060)",
                "A.9-1|C.1-1|(300A,00B0)/(0008,0103)",
                "A.9-1|C.2-1|(0028,9110)/(0028,0030)",
            ]
        );
        assert_eq!(
            counts,
            BTreeMap::from([("Image".to_owned(), 3), ("Plan".to_owned(), 2)])
        );
        assert_eq!(worklist.dataset, "worklist_1c2c");
        assert_eq!(worklist.tables, ["C.1-1", "10-1", "C.2-1"]);

        // An included row keeps its own table, Type and xml:id, which finds
        // its text; the row holds no text of its own.
        let code = &worklist.rows[1];
        assert_eq!(code.table, "10-1");
        assert_eq!(code.module, "C.1-1");
        assert_eq!(code.attribute_type, "2C");
        assert_eq!(code.xml_id, "para_10-1_0008");
        let json = crate::dataset_json(&worklist).unwrap();
        assert!(!json.contains("\"condition\""), "{json}");
        assert!(!json.contains("Required if"), "{json}");
        // A functional group row's path starts in the group's item.
        let spacing = &worklist.rows[4];
        assert_eq!(spacing.kind, IodRowKind::FunctionalGroup);
        assert_eq!(spacing.path, ["(0028,9110)", "(0028,0030)"]);
    }

    #[test]
    fn an_unknown_iod_or_a_row_without_a_description_fails() {
        let modules = modules();
        let descriptions = descriptions(&modules);
        let error =
            worklist_dataset("2026c", &iods(), &modules, &descriptions, &["Nothing"]).unwrap_err();
        assert!(error.contains("no IOD named \"Nothing\""), "{error}");

        let mut lacking = descriptions.clone();
        lacking
            .rows
            .retain(|d| d.path.last().unwrap() != "(0008,0103)");
        let error = worklist_dataset("2026c", &iods(), &modules, &lacking, &["Plan"]).unwrap_err();
        assert!(
            error.contains("10-1|(0008,0103) has no description"),
            "{error}"
        );
    }

    #[test]
    fn a_repeated_key_or_a_missing_table_fails() {
        // The macro included twice under the same sequence gives its rows
        // twice at the same place.
        let mut twice = modules();
        twice
            .rows
            .insert(4, include("C.1-1", &["(300A,00B0)"], "10-1"));
        let descriptions = descriptions(&twice);
        let error =
            worklist_dataset("2026c", &iods(), &twice, &descriptions, &["Plan"]).unwrap_err();
        assert!(error.contains("appears more than once"), "{error}");

        let mut missing = modules();
        missing.rows.push(include("C.1-1", &[], "10-99"));
        let error =
            worklist_dataset("2026c", &iods(), &missing, &descriptions, &["Plan"]).unwrap_err();
        assert!(error.contains("does not expand"), "{error}");
    }

    #[test]
    fn conditional_rows_are_the_1c_and_2c_attributes() {
        assert!(is_conditional(&row("C.1-1", &[], "(300C,0060)", "1C")));
        assert!(is_conditional(&row("C.1-1", &[], "(300C,0060)", "2C")));
        assert!(!is_conditional(&row("C.1-1", &[], "(300C,0060)", "1")));
        assert!(!is_conditional(&include("C.1-1", &[], "10-1")));
    }
}
