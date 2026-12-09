// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The dataset drawn from PS3.15: `deid`, from Table E.1-1, the attributes
//! of the Application Level Confidentiality Profile and the action of the
//! Basic Profile and of each option on them.

use roxmltree::Node;
use sigiledit_standard::schema::DEID_TABLE;
use sigiledit_standard::{Dataset, DeidOption, DeidRow};

use crate::checked;
use crate::docbook::{Index, body_rows, cell_text, first_xml_id, is_docbook, render};

/// The headers of Table E.1-1's columns before the option columns, as the
/// table writes them with its links to PS3.6 and PS3.3 rendered.
const LEADING_HEADERS: [&str; 5] = [
    "Attribute Name",
    "Tag",
    "Retd. (from PS3.6)",
    "In Std. Comp. IOD (from PS3.3)",
    "Basic Prof.",
];

/// The number of columns of Table E.1-1.
const COLUMNS: usize = LEADING_HEADERS.len() + DeidOption::ALL.len();

/// Every header Table E.1-1 must have, in order.
fn expected_headers() -> Vec<&'static str> {
    LEADING_HEADERS
        .into_iter()
        .chain(DeidOption::ALL.iter().map(|o| o.header()))
        .collect()
}

/// The texts of a table's first header row, with links rendered.
fn rendered_headers(index: &Index, table: &Node) -> Vec<String> {
    table
        .children()
        .filter(|n| is_docbook(n, "thead"))
        .flat_map(|head| head.children().filter(|n| is_docbook(n, "tr")))
        .next()
        .map(|tr| {
            tr.children()
                .filter(|n| is_docbook(n, "th") || is_docbook(n, "td"))
                .map(|th| render(index, &th))
                .collect()
        })
        .unwrap_or_default()
}

/// The `deid` dataset: every row of PS3.15 Table E.1-1, each cell as the
/// table writes it. A blank option cell stays blank. The columns must be
/// exactly those of [`expected_headers`], and every row must be read, so the
/// dataset has as many rows as the table.
pub fn deid_dataset(ps3_15: &Index, edition: &str) -> Result<Dataset<DeidRow>, String> {
    let table = ps3_15.table(&format!("table_{DEID_TABLE}"))?;
    let headers = rendered_headers(ps3_15, &table);
    let expected = expected_headers();
    if headers != expected {
        return Err(format!(
            "table {DEID_TABLE} has the columns {headers:?}, not {expected:?}"
        ));
    }
    let rows = body_rows(&table)
        .iter()
        .enumerate()
        .map(|(index, cells)| {
            if cells.len() != COLUMNS {
                return Err(format!(
                    "table {DEID_TABLE}, row {}: {} cells, not {COLUMNS}",
                    index + 1,
                    cells.len()
                ));
            }
            let text: Vec<String> = cells.iter().map(cell_text).collect();
            let xml_id = first_xml_id(&cells[0]).ok_or_else(|| {
                format!(
                    "table {DEID_TABLE}, row {}: the first cell has no xml:id",
                    index + 1
                )
            })?;
            let [
                name,
                tag,
                retired,
                in_std_comp_iod,
                basic,
                retain_safe_private,
                retain_uids,
                retain_device_identity,
                retain_institution_identity,
                retain_patient_characteristics,
                retain_longitudinal_full_dates,
                retain_longitudinal_modified_dates,
                clean_descriptors,
                clean_structured_content,
                clean_graphics,
            ]: [String; COLUMNS] = text.try_into().expect("the cell count was checked");
            Ok(DeidRow {
                name,
                tag,
                retired,
                in_std_comp_iod,
                basic,
                retain_safe_private,
                retain_uids,
                retain_device_identity,
                retain_institution_identity,
                retain_patient_characteristics,
                retain_longitudinal_full_dates,
                retain_longitudinal_modified_dates,
                clean_descriptors,
                clean_structured_content,
                clean_graphics,
                edition: edition.to_owned(),
                table: DEID_TABLE.to_owned(),
                xml_id,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    checked(Dataset {
        dataset: "deid".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.15".to_owned(),
        tables: vec![DEID_TABLE.to_owned()],
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    /// A header cell, in bold as the Standard writes them.
    fn th(text: &str) -> String {
        format!(r#"<th><para><emphasis role="bold">{text}</emphasis></para></th>"#)
    }

    /// A body row: its id, then each cell's text, blank where empty.
    fn row(id: &str, cells: &[&str]) -> String {
        let mut out = String::from("<tr>");
        for (index, text) in cells.iter().enumerate() {
            if text.is_empty() {
                out.push_str(r#"<td align="center" colspan="1" rowspan="1"/>"#);
            } else {
                out.push_str(&format!(
                    r#"<td><para xml:id="{id}_{index}">{text}</para></td>"#
                ));
            }
        }
        out.push_str("</tr>\n");
        out
    }

    /// A row's leading cells, then its option cells.
    fn with<'a>(leading: [&'a str; 5], options: [&'a str; 10]) -> Vec<&'a str> {
        leading.into_iter().chain(options).collect()
    }

    /// A small PS3.15 in the shape of the real one: the 15 columns with
    /// links to PS3.6 and PS3.3 in two headers, blank option cells, a
    /// repeating group, compound codes and the row of private attributes.
    fn ps3_15() -> String {
        let mut headers = String::new();
        for header in [
            "Attribute Name",
            "Tag",
            r#"Retd. (from <olink targetdoc="PS3.6" targetptr="PS3.6" xrefstyle="select: labelnumber"/>)"#,
            r#"In Std. Comp. IOD (from <olink targetdoc="PS3.3" targetptr="PS3.3" xrefstyle="select: labelnumber"/>)"#,
            "Basic Prof.",
        ] {
            headers.push_str(&th(header));
        }
        for option in DeidOption::ALL {
            headers.push_str(&th(option.header()));
        }
        let blank = [""; 10];
        let mut body = String::new();
        body.push_str(&row(
            "p_name",
            &with(["Patient's Name", "(0010,0010)", "N", "Y", "Z"], blank),
        ));
        let mut uids = blank;
        uids[1] = "K";
        body.push_str(&row(
            "p_study_uid",
            &with(["Study Instance UID", "(0020,000D)", "N", "Y", "U"], uids),
        ));
        let mut curve = blank;
        curve[9] = "C";
        body.push_str(&row(
            "p_curve",
            &with(["Curve Data", "(50xx,xxxx)", "Y", "N", "X"], curve),
        ));
        let mut device = blank;
        device[2] = "K";
        body.push_str(&row(
            "p_serial",
            &with(
                ["Device Serial Number", "(0018,1000)", "N", "Y", "X/Z/D"],
                device,
            ),
        ));
        let mut referenced = blank;
        referenced[1] = "K";
        body.push_str(&row(
            "p_ref",
            &with(
                [
                    "Referenced Image Sequence",
                    "(0008,1140)",
                    "N",
                    "Y",
                    "X/Z/U*",
                ],
                referenced,
            ),
        ));
        let mut private = blank;
        private[0] = "C";
        body.push_str(&row(
            "p_private",
            &with(
                [
                    "Private Attributes",
                    "<emphasis role=\"italic\">(gggg,eeee) where gggg is odd</emphasis>",
                    "N",
                    "N",
                    "X",
                ],
                private,
            ),
        ));
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<book xmlns="http://docbook.org/ns/docbook" xml:id="PS3.15">
<subtitle>DICOM PS3.15 2026c - Security and System Management Profiles</subtitle>
<table xml:id="table_E.1-1" label="E.1-1"><thead><tr>{headers}</tr></thead><tbody>
{body}</tbody></table>
</book>"#
        )
    }

    fn deid(xml: &str) -> Result<Dataset<DeidRow>, String> {
        let doc = Document::parse(xml).unwrap();
        deid_dataset(&Index::new(&doc), "2026c")
    }

    #[test]
    fn every_column_of_a_row_is_kept_with_its_source() {
        let dataset = deid(&ps3_15()).unwrap();
        assert_eq!(dataset.dataset, "deid");
        assert_eq!(dataset.part, "PS3.15");
        assert_eq!(dataset.tables, ["E.1-1"]);
        let uid = &dataset.rows[1];
        assert_eq!(
            uid,
            &DeidRow {
                name: "Study Instance UID".into(),
                tag: "(0020,000D)".into(),
                retired: "N".into(),
                in_std_comp_iod: "Y".into(),
                basic: "U".into(),
                retain_safe_private: String::new(),
                retain_uids: "K".into(),
                retain_device_identity: String::new(),
                retain_institution_identity: String::new(),
                retain_patient_characteristics: String::new(),
                retain_longitudinal_full_dates: String::new(),
                retain_longitudinal_modified_dates: String::new(),
                clean_descriptors: String::new(),
                clean_structured_content: String::new(),
                clean_graphics: String::new(),
                edition: "2026c".into(),
                table: "E.1-1".into(),
                xml_id: "p_study_uid_0".into(),
            }
        );
    }

    #[test]
    fn blanks_stay_blank_and_codes_are_kept_as_written() {
        let dataset = deid(&ps3_15()).unwrap();
        let by_tag = |tag: &str| dataset.rows.iter().find(|r| r.tag == tag).unwrap();

        let name = by_tag("(0010,0010)");
        assert_eq!(name.basic, "Z");
        for option in DeidOption::ALL {
            assert_eq!(name.option(option), "", "{option:?}");
        }

        let serial = by_tag("(0018,1000)");
        assert_eq!(serial.basic, "X/Z/D");
        assert_eq!(serial.retain_device_identity, "K");
        assert_eq!(by_tag("(0008,1140)").basic, "X/Z/U*");
    }

    #[test]
    fn repeating_groups_and_private_attributes_keep_their_tag_as_written() {
        let dataset = deid(&ps3_15()).unwrap();
        let curve = &dataset.rows[2];
        assert_eq!(curve.tag, "(50xx,xxxx)");
        assert_eq!(
            (curve.retired.as_str(), curve.in_std_comp_iod.as_str()),
            ("Y", "N")
        );
        assert_eq!(curve.clean_graphics, "C");
        let private = &dataset.rows[5];
        assert_eq!(private.tag, "(gggg,eeee) where gggg is odd");
        assert_eq!(private.retain_safe_private, "C");
    }

    #[test]
    fn the_dataset_has_a_row_for_each_row_of_the_table() {
        let xml = ps3_15();
        let table_rows = xml.matches("<tr>").count() - 1;
        assert_eq!(deid(&xml).unwrap().rows.len(), table_rows);
    }

    #[test]
    fn a_changed_column_is_an_error() {
        let renamed = ps3_15().replace("Rtn. UIDs Opt.", "Rtn. UID Opt.");
        let error = deid(&renamed).unwrap_err();
        assert!(error.contains("columns"), "{error}");

        let extra = ps3_15().replace("</tr></thead>", &(th("Clean Pixel Opt.") + "</tr></thead>"));
        assert!(deid(&extra).is_err());
    }

    #[test]
    fn a_row_with_a_missing_cell_is_an_error() {
        let short = ps3_15().replacen(r#"<td><para xml:id="p_curve_4">X</para></td>"#, "", 1);
        let error = deid(&short).unwrap_err();
        assert!(error.contains("row 3: 14 cells, not 15"), "{error}");
    }

    #[test]
    fn an_unknown_action_code_is_an_error() {
        let unknown = ps3_15().replace(">X/Z/D<", ">X/Z/Q<");
        let error = deid(&unknown).unwrap_err();
        assert!(error.contains("X/Z/Q"), "{error}");
    }

    #[test]
    fn a_row_without_an_xml_id_is_an_error() {
        let unnamed = ps3_15().replace(r#" xml:id="p_name_0""#, "");
        let error = deid(&unnamed).unwrap_err();
        assert!(error.contains("row 1"), "{error}");
    }

    #[test]
    fn a_missing_table_is_an_error() {
        let missing = ps3_15().replace("table_E.1-1", "table_E.1-2");
        assert!(deid(&missing).unwrap_err().contains("table_E.1-1"));
    }
}
