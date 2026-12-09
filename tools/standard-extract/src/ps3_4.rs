// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The dataset drawn from PS3.4: `sop_classes`, from Table B.5-1, with each
//! SOP Class's IOD and modality taken from the PS3.3 datasets.

use std::collections::{BTreeMap, HashMap};

use roxmltree::Node;
use sigiledit_standard::schema::SOP_CLASS_TABLE;
use sigiledit_standard::{
    AttributeValue, Dataset, Iod, IodRowKind, ModuleAttribute, ModuleIndex, SopClass, Uid, UidKind,
    ValueKind,
};

use crate::checked;
use crate::docbook::{Index, Link, body_rows, cell_links, cell_text, first_xml_id, table_label};
use crate::ps3_3::Notes;

/// The tag of Modality.
const MODALITY: &str = "(0008,0060)";

/// The modality of each IOD whose Series modules allow several, by hand:
/// the IOD's module table, the modality, and the PS3.3 `xml:id` of the
/// enumerated value it is. Each cites the RT Series Module's (Table C.8-37)
/// entry for its value, and the extractor checks that it still is one of
/// the IOD's enumerated Modality values.
pub const MODALITY_OVERRIDES: &[(&str, &str, &str)] = &[
    // RT Image
    ("A.17.3-1", "RTIMAGE", RT_SERIES_RTIMAGE),
    // RT Dose
    ("A.18.3-1", "RTDOSE", RT_SERIES_RTDOSE),
    // RT Structure Set
    ("A.19.3-1", "RTSTRUCT", RT_SERIES_RTSTRUCT),
    // RT Plan
    ("A.20.3-1", "RTPLAN", RT_SERIES_RTPLAN),
    // RT Beams Treatment Record
    ("A.29.3-1", "RTRECORD", RT_SERIES_RTRECORD),
    // RT Brachy Treatment Record
    ("A.30.3-1", "RTRECORD", RT_SERIES_RTRECORD),
    // RT Treatment Summary Record
    ("A.31.3-1", "RTRECORD", RT_SERIES_RTRECORD),
    // RT Ion Plan
    ("A.49-1", "RTPLAN", RT_SERIES_RTPLAN),
    // RT Ion Beams Treatment Record
    ("A.50-1", "RTRECORD", RT_SERIES_RTRECORD),
];

/// The RT Series Module's enumerated Modality entries, by `xml:id`.
const RT_SERIES_RTIMAGE: &str = "para_93464609-e5b6-409f-a2c9-15214d0cae30";
const RT_SERIES_RTDOSE: &str = "para_254195c2-16d9-4076-9f20-e2b509aa64f8";
const RT_SERIES_RTSTRUCT: &str = "para_8e5bae33-a74c-435e-a9c7-5ecc834d1724";
const RT_SERIES_RTPLAN: &str = "para_9d04ba00-6783-4956-9c78-cab4cebc0319";
const RT_SERIES_RTRECORD: &str = "para_ac8de6c1-06c0-4aab-8c64-aba2e19690d3";

/// The enumerated Modality values the Series modules of the IOD `iod` give
/// at their top level, each with its `xml:id`, once each, in order.
fn series_modalities<'v>(
    iod: &str,
    iods: &Dataset<Iod>,
    modules: &ModuleIndex,
    values: &HashMap<(&str, String), Vec<&'v AttributeValue>>,
) -> Result<Vec<(&'v str, &'v str)>, String> {
    let mut found: Vec<(&str, &str)> = Vec::new();
    let series = iods
        .rows
        .iter()
        .filter(|r| r.iod == iod && r.kind == IodRowKind::Module && r.ie == "Series");
    for module in series {
        let locations = modules
            .expand(&module.module_table)
            .ok_or_else(|| format!("IOD {iod}: module {} does not expand", module.module_table))?;
        for location in locations
            .iter()
            .filter(|l| l.depth() == 0 && l.row.tag == MODALITY)
        {
            let key = (location.row.table.as_str(), MODALITY.to_owned());
            for value in values.get(&key).into_iter().flatten() {
                if value.kind == ValueKind::Enumerated
                    && !found.iter().any(|(v, _)| *v == value.value)
                {
                    found.push((&value.value, &value.xml_id));
                }
            }
        }
    }
    Ok(found)
}

/// The IOD module table in the PS3.3 section `sect_id`, which must hold
/// exactly one of the `iods` IODs.
fn iod_in_section(ps3_3: &Index, sect_id: &str, iods: &Dataset<Iod>) -> Result<String, String> {
    let section = ps3_3
        .get(sect_id)
        .ok_or_else(|| format!("PS3.3 has no section {sect_id}"))?;
    let mut found: Vec<String> = section
        .descendants()
        .filter(|n| n.tag_name().name() == "table")
        .map(|t| table_label(&t))
        .filter(|label| iods.rows.iter().any(|r| r.iod == *label))
        .collect();
    found.dedup();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(format!(
            "PS3.3 {sect_id} holds {} IOD module tables, not one",
            found.len()
        )),
    }
}

/// The PS3.3 section an IOD cell of Table B.5-1 links to.
fn iod_section(cell: &Node, at: &str) -> Result<String, String> {
    let sections: Vec<String> = cell_links(cell)
        .into_iter()
        .filter_map(|link| match link {
            Link::Olink(doc, ptr) if doc == "PS3.3" && ptr.starts_with("sect_") => Some(ptr),
            _ => None,
        })
        .collect();
    match sections.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(format!(
            "{at}: the IOD cell links to {} sections",
            sections.len()
        )),
    }
}

/// The `sop_classes` dataset: each row of PS3.4 Table B.5-1, with its IOD
/// from `iods` and the modality the IOD fixes.
///
/// The modality is the one enumerated Modality value of the IOD's Series
/// modules; failing that, the IOD's entry in `overrides` (the extractor
/// passes [`MODALITY_OVERRIDES`]); and failing that, empty. A UID that is
/// not a SOP class in `uids`, an IOD that is not found, and an override that
/// is not needed, not used or not one of the IOD's values fail the
/// extraction.
#[allow(clippy::too_many_arguments)]
pub fn sop_classes_dataset(
    ps3_4: &Index,
    ps3_3: &Index,
    edition: &str,
    iods: &Dataset<Iod>,
    modules: &Dataset<ModuleAttribute>,
    values: &Dataset<AttributeValue>,
    uids: &[Uid],
    overrides: &[(&str, &str, &str)],
) -> Result<(Dataset<SopClass>, Notes), String> {
    let table = ps3_4.table(&format!("table_{SOP_CLASS_TABLE}"))?;
    let module_index = ModuleIndex::new(&modules.rows);
    let mut values_by_attribute: HashMap<(&str, String), Vec<&AttributeValue>> = HashMap::new();
    for value in &values.rows {
        values_by_attribute
            .entry((value.table.as_str(), value.path.join("/")))
            .or_default()
            .push(value);
    }
    let uids: HashMap<&str, &Uid> = uids.iter().map(|u| (u.uid.as_str(), u)).collect();

    let mut used_overrides = vec![false; overrides.len()];
    let mut no_modality: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut rows = Vec::new();
    for (number, cells) in body_rows(&table).iter().enumerate() {
        let at = format!("table {SOP_CLASS_TABLE}, row {}", number + 1);
        let [name, uid, iod_cell, ..] = cells.as_slice() else {
            return Err(format!("{at}: {} cells", cells.len()));
        };
        let name = cell_text(name);
        let uid = cell_text(uid).replace(' ', "");
        match uids.get(uid.as_str()) {
            Some(row) if row.kind == UidKind::SopClass => {}
            Some(_) => return Err(format!("{at}: {uid} is not a SOP class in uids")),
            None => return Err(format!("{at}: {uid} is not in uids")),
        }
        let iod = iod_in_section(ps3_3, &iod_section(iod_cell, &at)?, iods)
            .map_err(|e| format!("{at}: {e}"))?;

        let found = series_modalities(&iod, iods, &module_index, &values_by_attribute)?;
        let overridden = overrides.iter().position(|(t, _, _)| *t == iod);
        let (modality, modality_xml_id) = match (found.as_slice(), overridden) {
            ([(value, xml_id)], None) => ((*value).to_owned(), (*xml_id).to_owned()),
            ([_], Some(_)) => {
                return Err(format!(
                    "IOD {iod} fixes its modality; its override is not needed"
                ));
            }
            (_, Some(at_override)) => {
                let (_, value, xml_id) = overrides[at_override];
                if !found.contains(&(value, xml_id)) {
                    return Err(format!(
                        "IOD {iod}: the override {value} ({xml_id}) is not one of its \
                         enumerated Modality values {found:?}"
                    ));
                }
                used_overrides[at_override] = true;
                (value.to_owned(), xml_id.to_owned())
            }
            (_, None) => {
                let values: Vec<&str> = found.iter().map(|(v, _)| *v).collect();
                no_modality
                    .entry(iod.clone())
                    .or_default()
                    .push(format!("{name} {values:?}"));
                (String::new(), String::new())
            }
        };
        rows.push(SopClass {
            uid,
            name,
            iod,
            modality,
            modality_xml_id,
            edition: edition.to_owned(),
            table: SOP_CLASS_TABLE.to_owned(),
            xml_id: first_xml_id(&cells[0]).ok_or_else(|| format!("{at}: no xml:id"))?,
        });
    }
    if let Some(unused) = used_overrides.iter().position(|used| !used) {
        return Err(format!(
            "the modality override for IOD {} is not used",
            overrides[unused].0
        ));
    }
    let notes = no_modality
        .iter()
        .map(|(iod, classes)| format!("no modality for IOD {iod}: {}", classes.join("; ")))
        .collect();
    let dataset = checked(Dataset {
        dataset: "sop_classes".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.4".to_owned(),
        tables: vec![SOP_CLASS_TABLE.to_owned()],
        rows,
    })?;
    Ok((dataset, notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ps3_3::tests::ps3_3;
    use crate::{iods_dataset, modules_dataset, values_dataset};
    use roxmltree::Document;

    fn row(id: &str, name: &str, uid: &str, section: &str) -> String {
        format!(
            r#"<tr><td><para xml:id="{id}">{name}</para></td><td><para>{uid}</para></td><td><para><olink targetdoc="PS3.3" targetptr="{section}" xrefstyle="select: title"/></para></td><td/></tr>"#
        )
    }

    /// A small PS3.4 with Table B.5-1 in the shape of the real one: name,
    /// UID (with zero-width spaces), IOD and specialization.
    fn ps3_4() -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<book xmlns="http://docbook.org/ns/docbook" xml:id="PS3.4">
<subtitle>DICOM PS3.4 2026c - Service Class Specifications</subtitle>
<table label="B.5-1" xml:id="table_B.5-1"><caption>Standard SOP Classes</caption>
<thead><tr><th><para>SOP Class Name</para></th><th><para>SOP Class UID</para></th><th><para>IOD Specification</para></th><th><para>Specialization</para></th></tr></thead>
<tbody>{}{}{}</tbody></table>
</book>"#,
            row(
                "sc",
                "Secondary Capture Image Storage",
                "1.2.840.10008.5.1.4.1.1.&#x200B;7",
                "sect_A.8"
            ),
            row(
                "plan",
                "RT Plan Storage",
                "1.2.840.10008.5.1.4.1.1.481.5",
                "sect_A.20"
            ),
            row(
                "mr",
                "Enhanced MR Image Storage",
                "1.2.840.10008.5.1.4.1.1.4.1",
                "sect_A.36"
            ),
        )
    }

    fn uid(uid: &str, kind: UidKind) -> Uid {
        Uid {
            uid: uid.into(),
            name: "Name".into(),
            keyword: String::new(),
            kind,
            uid_type: "SOP Class".into(),
            retired: false,
            edition: "2026c".into(),
            table: "A-1".into(),
            xml_id: "u".into(),
        }
    }

    fn uids() -> Vec<Uid> {
        [
            "1.2.840.10008.5.1.4.1.1.7",
            "1.2.840.10008.5.1.4.1.1.481.5",
            "1.2.840.10008.5.1.4.1.1.4.1",
        ]
        .into_iter()
        .map(|u| uid(u, UidKind::SopClass))
        .collect()
    }

    const OVERRIDES: &[(&str, &str, &str)] = &[("A.20.3-1", "RTPLAN", "rt_plan_value")];

    fn sop_classes(
        ps3_3_xml: &str,
        ps3_4_xml: &str,
        uids: &[Uid],
        overrides: &[(&str, &str, &str)],
    ) -> Result<(Dataset<SopClass>, Notes), String> {
        let doc_3 = Document::parse(ps3_3_xml).unwrap();
        let doc_4 = Document::parse(ps3_4_xml).unwrap();
        let (ps3_3, ps3_4) = (Index::new(&doc_3), Index::new(&doc_4));
        let (iods, _) = iods_dataset(&ps3_3, "2026c")?;
        let (modules, _) = modules_dataset(&ps3_3, "2026c", &[])?;
        let (values, _) = values_dataset(&ps3_3, "2026c", &modules)?;
        sop_classes_dataset(
            &ps3_4, &ps3_3, "2026c", &iods, &modules, &values, uids, overrides,
        )
    }

    #[test]
    fn each_sop_class_has_its_iod_and_modality() {
        let (dataset, notes) = sop_classes(&ps3_3(), &ps3_4(), &uids(), OVERRIDES).unwrap();
        assert_eq!(dataset.dataset, "sop_classes");
        assert_eq!(dataset.part, "PS3.4");
        assert_eq!(dataset.tables, ["B.5-1"]);
        let found: Vec<(&str, &str, &str, &str)> = dataset
            .rows
            .iter()
            .map(|r| {
                (
                    r.uid.as_str(),
                    r.iod.as_str(),
                    r.modality.as_str(),
                    r.modality_xml_id.as_str(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("1.2.840.10008.5.1.4.1.1.7", "A.8-1", "", ""),
                (
                    "1.2.840.10008.5.1.4.1.1.481.5",
                    "A.20.3-1",
                    "RTPLAN",
                    "rt_plan_value"
                ),
                ("1.2.840.10008.5.1.4.1.1.4.1", "A.36-1", "MR", "mr_value"),
            ],
            "Secondary Capture fixes none; RT Plan by override; Enhanced MR by its one value"
        );
        assert_eq!(dataset.rows[1].name, "RT Plan Storage");
        assert_eq!(dataset.rows[1].xml_id, "plan");
        assert_eq!(
            notes,
            ["no modality for IOD A.8-1: Secondary Capture Image Storage []"]
        );
        let json = crate::dataset_json(&dataset).unwrap();
        assert_eq!(
            serde_json::from_str::<Dataset<SopClass>>(&json).unwrap(),
            dataset
        );
    }

    #[test]
    fn without_its_override_an_iod_with_several_modalities_has_none() {
        let (dataset, notes) = sop_classes(&ps3_3(), &ps3_4(), &uids(), &[]).unwrap();
        assert_eq!(dataset.rows[1].modality, "");
        assert!(
            notes.contains(
                &r#"no modality for IOD A.20.3-1: RT Plan Storage ["RTDOSE", "RTPLAN"]"#.to_owned()
            ),
            "{notes:?}"
        );
    }

    #[test]
    fn a_uid_that_is_not_a_sop_class_in_uids_fails() {
        let mut not_listed = uids();
        not_listed.remove(1);
        let error = sop_classes(&ps3_3(), &ps3_4(), &not_listed, OVERRIDES).unwrap_err();
        assert!(
            error.contains("1.2.840.10008.5.1.4.1.1.481.5 is not in uids"),
            "{error}"
        );

        let mut other_kind = uids();
        other_kind[1].kind = UidKind::Other;
        let error = sop_classes(&ps3_3(), &ps3_4(), &other_kind, OVERRIDES).unwrap_err();
        assert!(error.contains("is not a SOP class"), "{error}");
    }

    #[test]
    fn an_iod_that_does_not_resolve_fails() {
        let xml = ps3_4().replace(r#"targetptr="sect_A.36""#, r#"targetptr="sect_C.7.1.1""#);
        let error = sop_classes(&ps3_3(), &xml, &uids(), OVERRIDES).unwrap_err();
        assert!(error.contains("table B.5-1, row 3"), "{error}");
        let xml = ps3_4().replace(r#"targetptr="sect_A.36""#, r#"targetptr="sect_A.99""#);
        assert!(sop_classes(&ps3_3(), &xml, &uids(), OVERRIDES).is_err());
    }

    #[test]
    fn an_override_must_be_needed_used_and_one_of_the_iod_s_values() {
        let not_a_value = [("A.20.3-1", "RTIMAGE", "rt_plan_value")];
        let error = sop_classes(&ps3_3(), &ps3_4(), &uids(), &not_a_value).unwrap_err();
        assert!(
            error.contains("not one of its enumerated Modality values"),
            "{error}"
        );

        let wrong_source = [("A.20.3-1", "RTPLAN", "rt_dose_value")];
        assert!(sop_classes(&ps3_3(), &ps3_4(), &uids(), &wrong_source).is_err());

        let not_needed = [OVERRIDES[0], ("A.36-1", "MR", "mr_value")];
        let error = sop_classes(&ps3_3(), &ps3_4(), &uids(), &not_needed).unwrap_err();
        assert!(error.contains("not needed"), "{error}");

        let unused = [OVERRIDES[0], ("A.99-1", "RTDOSE", "rt_dose_value")];
        let error = sop_classes(&ps3_3(), &ps3_4(), &uids(), &unused).unwrap_err();
        assert!(error.contains("A.99-1 is not used"), "{error}");
    }

    #[test]
    fn every_override_cites_an_rt_series_entry() {
        let cited = [
            RT_SERIES_RTIMAGE,
            RT_SERIES_RTDOSE,
            RT_SERIES_RTSTRUCT,
            RT_SERIES_RTPLAN,
            RT_SERIES_RTRECORD,
        ];
        for (iod, modality, xml_id) in MODALITY_OVERRIDES {
            assert!(cited.contains(xml_id), "{iod}");
            assert!(
                sigiledit_standard::schema::is_code_string(modality),
                "{iod}"
            );
        }
    }
}
