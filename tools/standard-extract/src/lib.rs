// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The extractor for SigilEdit's bundled DICOM Standard data.
//!
//! It reads the DocBook XML of one pinned edition of the Standard, checks
//! each part against the SHA-256 recorded in the pin, and writes the
//! datasets `sigiledit-standard` compiles in: the structured data to its
//! `data` folder, and the text quoted from the Standard to its `text`
//! folder, which is left out of the public repository. Each row is checked
//! against the dataset's schema before anything is written.
//!
//! This crate is a build-time tool for the repository and is not part of the
//! app. See `crates/sigiledit-standard/data/README.md` for how to run it.

pub mod diff;
pub mod docbook;
pub mod ps3_15;
pub mod ps3_16;
pub mod ps3_3;
pub mod ps3_4;
pub mod references;
pub mod rules;
pub mod sources;
pub mod worklist;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use roxmltree::Document;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sigiledit_standard::schema::{ELEMENT_TABLES, UID_TABLE};
use sigiledit_standard::{Dataset, Element, Pin, PinnedPart, Uid, UidKind};

use docbook::Cell;

pub use ps3_3::{
    FREE_TEXT_ROWS, Notes, descriptions_dataset, iods_dataset, modules_dataset, sections_dataset,
    value_list_kind, values_dataset,
};
pub use ps3_4::{MODALITY_OVERRIDES, sop_classes_dataset};
pub use ps3_15::deid_dataset;
pub use ps3_16::{RT_IODS, context_groups_dataset, rt_cids};
pub use references::{
    Candidate, CandidateRule, Status, candidate_statuses, proposed_target, reference_candidates,
    reference_counts, reference_coverage,
};
pub use rules::{
    charset_rules, check_rules, condition_rules, reference_exclusion_rules, reference_rules,
    vr_rules,
};
pub use sources::{Citation, citations, sources_dataset};
pub use worklist::worklist_dataset;

/// The DocBook XML parts the extractor reads: the part and its path below the
/// edition's DocBook folder, in the order of the parts.
pub const PARTS: [(&str, &str); 6] = [
    ("PS3.3", "part03/part03.xml"),
    ("PS3.4", "part04/part04.xml"),
    ("PS3.5", "part05/part05.xml"),
    ("PS3.6", "part06/part06.xml"),
    ("PS3.15", "part15/part15.xml"),
    ("PS3.16", "part16/part16.xml"),
];

/// The address of an edition's DocBook folder.
pub fn source_url(edition: &str) -> String {
    format!("https://dicom.nema.org/medical/dicom/{edition}/source/docbook/")
}

/// The SHA-256 of `bytes`, as 64 lower-case hexadecimal digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// The pin's entry for `part`, such as `PS3.3`, or an error if the pin lacks
/// it.
pub fn pinned_part<'a>(pin: &'a Pin, part: &str) -> Result<&'a PinnedPart, String> {
    pin.parts.iter().find(|p| p.part == part).ok_or_else(|| {
        format!(
            "edition {} pins no {part}: run `pin` first to pin every part the extractor reads",
            pin.edition
        )
    })
}

/// Checks that a part's XML is the one pinned: its SHA-256 matches the pin's.
/// [`verify_edition`] checks the edition its subtitle names.
pub fn verify_part(pin: &Pin, part: &PinnedPart, xml: &[u8]) -> Result<(), String> {
    let actual = sha256_hex(xml);
    if actual != part.sha256 {
        return Err(format!(
            "{} has SHA-256 {actual}, but edition {} pins {}",
            part.path, pin.edition, part.sha256
        ));
    }
    Ok(())
}

/// Checks that the book's subtitle names `edition`, such as
/// `DICOM PS3.6 2026c - Data Dictionary`.
pub fn verify_edition(doc: &Document, edition: &str) -> Result<(), String> {
    let subtitle = docbook::subtitle(doc).unwrap_or_default();
    if subtitle.split_whitespace().any(|word| word == edition) {
        Ok(())
    } else {
        Err(format!("the book is {subtitle:?}, not edition {edition}"))
    }
}

/// A pin of `edition` for the parts in `xml`, given as each part, its path
/// and its bytes.
pub fn make_pin(edition: &str, xml: &[(&str, &str, &[u8])]) -> Pin {
    Pin {
        edition: edition.to_owned(),
        source: source_url(edition),
        parts: xml
            .iter()
            .map(|(part, path, bytes)| PinnedPart {
                part: (*part).to_owned(),
                path: (*path).to_owned(),
                sha256: sha256_hex(bytes),
            })
            .collect(),
    }
}

/// The first paragraph `xml:id` of a row's first cell, which every row needs.
fn row_xml_id(table: &str, index: usize, cells: &[Cell]) -> Result<String, String> {
    cells.first().and_then(|c| c.xml_id.clone()).ok_or_else(|| {
        format!(
            "table {table}, row {}: the first cell has no xml:id",
            index + 1
        )
    })
}

/// The VRs of a PS3.6 VR cell: `US or SS` is two. `See Note` (the item and
/// delimitation tags) and an empty cell give none.
pub fn parse_vr(text: &str) -> Result<Vec<String>, String> {
    if text.is_empty() || text.starts_with("See Note") {
        return Ok(Vec::new());
    }
    text.split(" or ")
        .map(|vr| {
            if vr.len() == 2 && vr.bytes().all(|b| b.is_ascii_uppercase()) {
                Ok(vr.to_owned())
            } else {
                Err(format!("{text:?} is not a VR or a list of VRs"))
            }
        })
        .collect()
}

/// The element rows of one PS3.6 table of data elements (6-1, 7-1, 8-1 or 9-1),
/// whose columns are tag, name, keyword, VR, VM and a retired note.
pub fn element_rows(doc: &Document, edition: &str, table: &str) -> Result<Vec<Element>, String> {
    docbook::table_rows(doc, &format!("table_{table}"))?
        .iter()
        .enumerate()
        .map(|(index, cells)| {
            let [tag, name, keyword, vr, vm, note] = cells.as_slice() else {
                return Err(format!(
                    "table {table}, row {}: {} cells, not 6",
                    index + 1,
                    cells.len()
                ));
            };
            Ok(Element {
                tag: tag.text.to_ascii_uppercase().replace('X', "x"),
                keyword: keyword.text.clone(),
                name: name.text.clone(),
                vr: parse_vr(&vr.text).map_err(|e| format!("{}: {e}", tag.text))?,
                vm: vm.text.clone(),
                retired: note.text.starts_with("RET"),
                note: note.text.clone(),
                edition: edition.to_owned(),
                table: table.to_owned(),
                xml_id: row_xml_id(table, index, cells)?,
            })
        })
        .collect()
}

/// The UID rows of PS3.6 Table A-1, whose columns are UID, name, keyword,
/// type and part.
pub fn uid_rows(doc: &Document, edition: &str) -> Result<Vec<Uid>, String> {
    docbook::table_rows(doc, &format!("table_{UID_TABLE}"))?
        .iter()
        .enumerate()
        .map(|(index, cells)| {
            let [uid, name, keyword, uid_type, _part] = cells.as_slice() else {
                return Err(format!(
                    "table {UID_TABLE}, row {}: {} cells, not 5",
                    index + 1,
                    cells.len()
                ));
            };
            Ok(Uid {
                uid: uid.text.replace(' ', ""),
                name: name.text.clone(),
                keyword: keyword.text.clone(),
                kind: UidKind::from_uid_type(&uid_type.text),
                uid_type: uid_type.text.clone(),
                retired: name.text.ends_with("(Retired)"),
                edition: edition.to_owned(),
                table: UID_TABLE.to_owned(),
                xml_id: row_xml_id(UID_TABLE, index, cells)?,
            })
        })
        .collect()
}

/// The `elements` dataset: every row of PS3.6 Tables 6-1, 7-1, 8-1 and 9-1.
pub fn elements_dataset(ps3_6: &Document, edition: &str) -> Result<Dataset<Element>, String> {
    let mut rows = Vec::new();
    for table in ELEMENT_TABLES {
        rows.extend(element_rows(ps3_6, edition, table)?);
    }
    checked(Dataset {
        dataset: "elements".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.6".to_owned(),
        tables: ELEMENT_TABLES.map(str::to_owned).to_vec(),
        rows,
    })
}

/// The `uids` dataset: every row of PS3.6 Table A-1.
pub fn uids_dataset(ps3_6: &Document, edition: &str) -> Result<Dataset<Uid>, String> {
    checked(Dataset {
        dataset: "uids".to_owned(),
        edition: edition.to_owned(),
        part: "PS3.6".to_owned(),
        tables: vec![UID_TABLE.to_owned()],
        rows: uid_rows(ps3_6, edition)?,
    })
}

/// `dataset`, or every way it breaks its schema.
pub(crate) fn checked<R: sigiledit_standard::schema::Row>(
    dataset: Dataset<R>,
) -> Result<Dataset<R>, String> {
    let violations = dataset.violations();
    if violations.is_empty() {
        Ok(dataset)
    } else {
        Err(format!(
            "the {} dataset breaks its schema:\n  {}",
            dataset.dataset,
            violations.join("\n  ")
        ))
    }
}

/// A dataset as the JSON file `sigiledit-standard` compiles in: pretty
/// printed, with one row per line so a new edition's changes read as a diff.
pub fn dataset_json<R: Serialize>(dataset: &Dataset<R>) -> Result<String, String> {
    let mut out = String::from("{\n");
    let _ = writeln!(out, "  \"dataset\": {},", compact(&dataset.dataset)?);
    let _ = writeln!(out, "  \"edition\": {},", compact(&dataset.edition)?);
    let _ = writeln!(out, "  \"part\": {},", compact(&dataset.part)?);
    let _ = writeln!(out, "  \"tables\": {},", compact(&dataset.tables)?);
    out.push_str("  \"rows\": [\n");
    for (index, row) in dataset.rows.iter().enumerate() {
        let comma = if index + 1 < dataset.rows.len() {
            ","
        } else {
            ""
        };
        let _ = writeln!(out, "    {}{comma}", compact(row)?);
    }
    out.push_str("  ]\n}\n");
    Ok(out)
}

/// The edition pin as the JSON file `sigiledit-standard` compiles in.
pub fn pin_json(pin: &Pin) -> Result<String, String> {
    serde_json::to_string_pretty(pin)
        .map(|json| json + "\n")
        .map_err(|e| e.to_string())
}

/// `value` as one line of JSON, as a row of a dataset file is written.
pub fn compact<T: Serialize + ?Sized>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

/// One attribute of the Innolitics `attributes.json` cross-check: its tag,
/// keyword and VM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossCheckAttribute {
    /// The tag as Innolitics writes it, such as `(60XX,3000)`.
    pub tag: String,
    /// The keyword.
    pub keyword: String,
    /// The VM.
    pub vm: String,
}

/// A tag compared without regard to case: `(60xx,3000)` and `(60XX,3000)`
/// are the same tag.
pub fn tag_key(tag: &str) -> String {
    tag.to_ascii_uppercase()
}

/// A field of a cross-check entry as text, or `""` if it is absent or null.
fn text_field(entry: &Value, name: &str) -> Result<String, String> {
    match entry.get(name) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Err(format!("the field {name:?} is {other}, not text")),
    }
}

/// The entries of a cross-check file, which is a JSON list of objects.
fn cross_check_entries(json: &str) -> Result<Vec<Value>, String> {
    match serde_json::from_str::<Value>(json).map_err(|e| e.to_string())? {
        Value::Array(entries) => Ok(entries),
        _ => Err("the cross-check file is not a JSON list".to_owned()),
    }
}

/// The attributes of the Innolitics `attributes.json`, from its `tag`,
/// `keyword` and `valueMultiplicity` fields. Every entry needs a tag.
pub fn cross_check_attributes(json: &str) -> Result<Vec<CrossCheckAttribute>, String> {
    cross_check_entries(json)?
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let attribute = CrossCheckAttribute {
                tag: text_field(entry, "tag")?,
                keyword: text_field(entry, "keyword")?,
                vm: text_field(entry, "valueMultiplicity")?,
            };
            if attribute.tag.is_empty() {
                Err(format!("attribute {} has no tag", index + 1))
            } else {
                Ok(attribute)
            }
        })
        .collect()
}

/// The SOP Class UIDs of the Innolitics `sops.json`, from its `id` field.
/// Every entry needs one.
pub fn cross_check_sop_classes(json: &str) -> Result<Vec<String>, String> {
    cross_check_entries(json)?
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let uid = text_field(entry, "id")?;
            if uid.is_empty() {
                Err(format!("SOP class {} has no id", index + 1))
            } else {
                Ok(uid)
            }
        })
        .collect()
}

/// A field on which a tag both sides have differs: the tag, ours, theirs.
pub type Difference = (String, String, String);

/// The outcome of comparing `elements` with the Innolitics attributes, tag by
/// tag, without regard to the case of the tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ElementsCheck {
    /// The number of rows in `elements`.
    pub ours: usize,
    /// The number of Innolitics attributes.
    pub theirs: usize,
    /// Tags Innolitics has and `elements` lacks, as Innolitics writes them.
    pub missing: Vec<String>,
    /// Tags `elements` has and Innolitics lacks, as `elements` writes them:
    /// expected for attributes added since the edition Innolitics follows.
    pub extra: Vec<String>,
    /// Tags whose VM differs.
    pub vm_differs: Vec<Difference>,
    /// Tags whose keyword differs: expected where the Standard renamed one
    /// since the edition Innolitics follows.
    pub keyword_differs: Vec<Difference>,
}

impl ElementsCheck {
    /// Whether every Innolitics tag is in `elements` with the same VM.
    /// Keyword differences and extra tags are reported but do not fail it.
    pub fn passes(&self) -> bool {
        self.missing.is_empty() && self.vm_differs.is_empty()
    }
}

/// Compares `elements` with the Innolitics attributes.
pub fn check_elements(elements: &[Element], theirs: &[CrossCheckAttribute]) -> ElementsCheck {
    let ours: BTreeMap<String, &Element> = elements.iter().map(|e| (tag_key(&e.tag), e)).collect();
    let their_tags: BTreeSet<String> = theirs.iter().map(|a| tag_key(&a.tag)).collect();
    let mut check = ElementsCheck {
        ours: elements.len(),
        theirs: theirs.len(),
        ..ElementsCheck::default()
    };
    for attribute in theirs {
        let Some(element) = ours.get(&tag_key(&attribute.tag)) else {
            check.missing.push(attribute.tag.clone());
            continue;
        };
        if element.vm != attribute.vm {
            check.vm_differs.push((
                element.tag.clone(),
                element.vm.clone(),
                attribute.vm.clone(),
            ));
        }
        if element.keyword != attribute.keyword {
            check.keyword_differs.push((
                element.tag.clone(),
                element.keyword.clone(),
                attribute.keyword.clone(),
            ));
        }
    }
    check.extra = elements
        .iter()
        .filter(|e| !their_tags.contains(&tag_key(&e.tag)))
        .map(|e| e.tag.clone())
        .collect();
    check
}

/// The outcome of comparing `uids` with the Innolitics SOP classes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UidsCheck {
    /// The number of SOP classes in `uids`.
    pub ours: usize,
    /// The number of Innolitics SOP classes.
    pub theirs: usize,
    /// Innolitics SOP Class UIDs that `uids` lacks.
    pub missing: Vec<String>,
    /// Innolitics SOP Class UIDs that `uids` has, but not as a SOP class.
    pub not_sop_class: Vec<String>,
}

impl UidsCheck {
    /// Whether every Innolitics SOP class is a SOP class in `uids`.
    pub fn passes(&self) -> bool {
        self.missing.is_empty() && self.not_sop_class.is_empty()
    }
}

/// Compares `uids` with the Innolitics SOP Class UIDs.
pub fn check_uids(uids: &[Uid], sop_classes: &[String]) -> UidsCheck {
    let ours: BTreeMap<&str, &Uid> = uids.iter().map(|u| (u.uid.as_str(), u)).collect();
    let mut check = UidsCheck {
        ours: uids.iter().filter(|u| u.kind == UidKind::SopClass).count(),
        theirs: sop_classes.len(),
        ..UidsCheck::default()
    };
    for uid in sop_classes {
        match ours.get(uid.as_str()) {
            None => check.missing.push(uid.clone()),
            Some(row) if row.kind != UidKind::SopClass => check.not_sop_class.push(uid.clone()),
            Some(_) => {}
        }
    }
    check
}

/// Reads a file, naming it in the error.
pub fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small PS3.6 in the shape of the real one, with the cases the real
    /// tables hold: italic retired rows, zero-width spaces, several VRs,
    /// `See Note` VRs, repeating groups, DICOS notes and empty cells.
    const PS3_6: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<book xmlns="http://docbook.org/ns/docbook" xml:id="PS3.6">
<subtitle>DICOM PS3.6 2026c - Data Dictionary</subtitle>
<table xml:id="table_6-1"><thead><tr><th><para>Tag</para></th></tr></thead><tbody>
<tr><td><para xml:id="p_len"><emphasis role="italic">(0008,0001)</emphasis></para></td>
    <td><para xml:id="a1"><emphasis role="italic">Length to End</emphasis></para></td>
    <td><para xml:id="a2"><emphasis role="italic">Length&#x200B;To&#x200B;End</emphasis></para></td>
    <td><para xml:id="a3"><emphasis role="italic">UL</emphasis></para></td>
    <td><para xml:id="a4"><emphasis role="italic">1</emphasis></para></td>
    <td><para xml:id="a5"><emphasis role="italic">RET</emphasis></para></td></tr>
<tr><td><para xml:id="p_gantry">(300A,011E)</para></td><td><para xml:id="b1">Gantry Angle</para></td>
    <td><para xml:id="b2">Gantry&#x200B;Angle</para></td><td><para xml:id="b3">DS</para></td>
    <td><para xml:id="b4">1</para></td><td><para xml:id="b5"/></td></tr>
<tr><td><para xml:id="p_lut">(0028,1200)</para></td><td><para xml:id="c1">Gray Lookup Table Data</para></td>
    <td><para xml:id="c2">Gray&#x200B;Lookup&#x200B;Table&#x200B;Data</para></td>
    <td><para xml:id="c3">US or SS or OW</para></td><td><para xml:id="c4">1-n or 1</para></td>
    <td><para xml:id="c5">RET (2004)</para></td></tr>
<tr><td><para xml:id="p_ov">(60xx,3000)</para></td><td><para xml:id="d1">Overlay Data</para></td>
    <td><para xml:id="d2">OverlayData</para></td><td><para xml:id="d3">OB or OW</para></td>
    <td><para xml:id="d4">1</para></td><td/></tr>
<tr><td><para xml:id="p_item">(FFFE,E000)</para></td><td><para xml:id="e1">Item</para></td>
    <td><para xml:id="e2">Item</para></td><td><para xml:id="e3">See Note</para></td>
    <td><para xml:id="e4">1</para></td><td><para xml:id="e5"/></td></tr>
<tr><td><para xml:id="p_gone">(0008,0202)</para></td><td><para xml:id="f1"/></td><td><para xml:id="f2"/></td>
    <td><para xml:id="f3"/></td><td><para xml:id="f4"/></td><td><para xml:id="f5">RET (2020c)</para></td></tr>
<tr><td><para xml:id="p_dicos">(4010,0001)</para></td><td><para xml:id="g1">Low Energy Detectors</para></td>
    <td><para xml:id="g2">LowEnergyDetectors</para></td><td><para xml:id="g3">CS</para></td>
    <td><para xml:id="g4">1</para></td><td><para xml:id="g5">DICOS</para></td></tr>
</tbody></table>
<table xml:id="table_7-1"><tbody>
<tr><td><para xml:id="p_ts">(0002,0010)</para></td><td><para xml:id="h1">Transfer Syntax UID</para></td>
    <td><para xml:id="h2">Transfer&#x200B;Syntax&#x200B;UID</para></td><td><para xml:id="h3">UI</para></td>
    <td><para xml:id="h4">1</para></td><td><para xml:id="h5"/></td></tr>
</tbody></table>
<table xml:id="table_8-1"><tbody>
<tr><td><para xml:id="p_drs">(0004,1220)</para></td><td><para xml:id="i1">Directory Record Sequence</para></td>
    <td><para xml:id="i2">DirectoryRecordSequence</para></td><td><para xml:id="i3">SQ</para></td>
    <td><para xml:id="i4">1</para></td><td><para xml:id="i5"/></td></tr>
</tbody></table>
<table xml:id="table_9-1"><tbody>
<tr><td><para xml:id="p_cffg">(0006,0001)</para></td><td><para xml:id="n1">Current Frame Functional Groups Sequence</para></td>
    <td><para xml:id="n2">Current&#x200B;Frame&#x200B;Functional&#x200B;Groups&#x200B;Sequence</para></td><td><para xml:id="n3">SQ</para></td>
    <td><para xml:id="n4">1</para></td><td align="left" colspan="1" rowspan="1"/></tr>
</tbody></table>
<table xml:id="table_A-1"><tbody>
<tr><td><para xml:id="u_ver">1.2.840.10008.1.&#x200B;1</para></td><td><para xml:id="j1">Verification SOP Class</para></td>
    <td><para xml:id="j2">Verification</para></td><td><para xml:id="j3">SOP Class</para></td>
    <td><para xml:id="j4"><olink targetdoc="PS3.4" targetptr="PS3.4"/></para></td></tr>
<tr><td><para xml:id="u_ts">1.2.840.10008.1.&#x200B;2.&#x200B;1</para></td><td><para xml:id="k1">Explicit VR Little Endian</para></td>
    <td><para xml:id="k2">Explicit&#x200B;VR&#x200B;Little&#x200B;Endian</para></td><td><para xml:id="k3">Transfer Syntax</para></td>
    <td><para xml:id="k4"><olink targetdoc="PS3.5" targetptr="PS3.5"/></para></td></tr>
<tr><td><para xml:id="u_old"><emphasis role="italic">1.2.840.10008.3.1.2.&#x200B;1.&#x200B;1</emphasis></para></td>
    <td><para xml:id="l1"><emphasis role="italic">Detached Patient Management SOP Class (Retired)</emphasis></para></td>
    <td><para xml:id="l2">
<emphasis role="italic">Detached&#x200B;Patient&#x200B;Management</emphasis>
</para></td>
    <td><para xml:id="l3"><emphasis role="italic">SOP Class</emphasis></para></td>
    <td><para xml:id="l4"><emphasis role="italic"><olink targetdoc="PS3.4" targetptr="PS3.4"/> (2004)</emphasis></para></td></tr>
<tr><td><para xml:id="u_meta">1.2.840.10008.3.1.2.1.4</para></td><td><para xml:id="m1">Detached Patient Management Meta SOP Class (Retired)</para></td>
    <td><para xml:id="m2">DetachedPatientManagementMeta</para></td><td><para xml:id="m3">Meta SOP Class</para></td>
    <td><para xml:id="m4"/></td></tr>
</tbody></table>
</book>"#;

    fn doc() -> Document<'static> {
        Document::parse(PS3_6).unwrap()
    }

    #[test]
    fn sha256_is_lower_case_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    fn pin_for(xml: &[u8]) -> Pin {
        make_pin("2026c", &[("PS3.6", "part06/part06.xml", xml)])
    }

    #[test]
    fn a_new_pin_records_the_edition_source_and_checksum() {
        let pin = pin_for(PS3_6.as_bytes());
        assert_eq!(pin.edition, "2026c");
        assert_eq!(
            pin.source,
            "https://dicom.nema.org/medical/dicom/2026c/source/docbook/"
        );
        assert_eq!(pin.parts[0].sha256, sha256_hex(PS3_6.as_bytes()));
        assert_eq!(pin.violations(), Vec::<String>::new());
    }

    #[test]
    fn the_pinned_part_passes_and_any_other_is_refused() {
        let pin = pin_for(PS3_6.as_bytes());
        assert_eq!(verify_part(&pin, &pin.parts[0], PS3_6.as_bytes()), Ok(()));
        let changed = PS3_6.replace("Gantry Angle", "Gantry Angel");
        let error = verify_part(&pin, &pin.parts[0], changed.as_bytes()).unwrap_err();
        assert!(error.contains("pins"), "{error}");
    }

    #[test]
    fn the_parts_read_are_ps3_3_ps3_4_ps3_5_ps3_6_ps3_15_and_ps3_16_in_order() {
        let parts: Vec<&str> = PARTS.iter().map(|(part, _)| *part).collect();
        assert_eq!(
            parts,
            ["PS3.3", "PS3.4", "PS3.5", "PS3.6", "PS3.15", "PS3.16"]
        );
        assert!(PARTS.iter().all(|(_, path)| path.ends_with(".xml")));
    }

    #[test]
    fn each_pinned_part_is_refused_if_it_changed() {
        let ps3_3 = b"<book>PS3.3 2026c</book>".as_slice();
        let ps3_4 = b"<book>PS3.4 2026c</book>".as_slice();
        let ps3_5 = b"<book>PS3.5 2026c</book>".as_slice();
        let ps3_15 = b"<book>PS3.15 2026c</book>".as_slice();
        let ps3_16 = b"<book>PS3.16 2026c</book>".as_slice();
        let pin = make_pin(
            "2026c",
            &[
                ("PS3.3", "part03/part03.xml", ps3_3),
                ("PS3.4", "part04/part04.xml", ps3_4),
                ("PS3.5", "part05/part05.xml", ps3_5),
                ("PS3.6", "part06/part06.xml", PS3_6.as_bytes()),
                ("PS3.15", "part15/part15.xml", ps3_15),
                ("PS3.16", "part16/part16.xml", ps3_16),
            ],
        );
        assert_eq!(pin.violations(), Vec::<String>::new());
        for (part, xml) in [
            ("PS3.3", ps3_3),
            ("PS3.4", ps3_4),
            ("PS3.5", ps3_5),
            ("PS3.6", PS3_6.as_bytes()),
            ("PS3.15", ps3_15),
            ("PS3.16", ps3_16),
        ] {
            let pinned = pinned_part(&pin, part).unwrap();
            assert_eq!(verify_part(&pin, pinned, xml), Ok(()), "{part}");
            let changed = [xml, b" "].concat();
            let error = verify_part(&pin, pinned, &changed).unwrap_err();
            assert!(error.contains(&pinned.path), "{error}");
        }
    }

    #[test]
    fn a_pin_without_a_part_is_refused() {
        let pin = pin_for(PS3_6.as_bytes());
        assert!(pinned_part(&pin, "PS3.6").is_ok());
        let error = pinned_part(&pin, "PS3.3").unwrap_err();
        assert!(error.contains("PS3.3"), "{error}");
        assert!(error.contains("run `pin` first"), "{error}");
    }

    #[test]
    fn the_book_must_be_the_pinned_edition() {
        assert_eq!(verify_edition(&doc(), "2026c"), Ok(()));
        assert!(verify_edition(&doc(), "2026e").is_err());
        assert!(verify_edition(&doc(), "2026").is_err());
    }

    #[test]
    fn vr_cells_give_one_or_more_vrs() {
        assert_eq!(parse_vr("DS").unwrap(), ["DS"]);
        assert_eq!(parse_vr("US or SS or OW").unwrap(), ["US", "SS", "OW"]);
        assert_eq!(parse_vr("See Note").unwrap(), Vec::<String>::new());
        assert_eq!(parse_vr("See Note 2").unwrap(), Vec::<String>::new());
        assert_eq!(parse_vr("").unwrap(), Vec::<String>::new());
        assert!(parse_vr("US/SS").is_err());
        assert!(parse_vr("ds").is_err());
    }

    #[test]
    fn element_rows_carry_every_column_and_their_source() {
        let rows = element_rows(&doc(), "2026c", "6-1").unwrap();
        assert_eq!(rows.len(), 7);
        let gantry = rows.iter().find(|e| e.tag == "(300A,011E)").unwrap();
        assert_eq!(
            gantry,
            &Element {
                tag: "(300A,011E)".into(),
                keyword: "GantryAngle".into(),
                name: "Gantry Angle".into(),
                vr: vec!["DS".into()],
                vm: "1".into(),
                retired: false,
                note: String::new(),
                edition: "2026c".into(),
                table: "6-1".into(),
                xml_id: "p_gantry".into(),
            }
        );
    }

    #[test]
    fn retired_and_noted_element_rows_are_marked() {
        let rows = element_rows(&doc(), "2026c", "6-1").unwrap();
        let by_tag = |tag: &str| rows.iter().find(|e| e.tag == tag).unwrap();

        let length = by_tag("(0008,0001)");
        assert!(length.retired);
        assert_eq!(length.keyword, "LengthToEnd");
        assert_eq!(length.note, "RET");

        let lut = by_tag("(0028,1200)");
        assert!(lut.retired);
        assert_eq!(lut.vr, ["US", "SS", "OW"]);
        assert_eq!(lut.vm, "1-n or 1");
        assert_eq!(lut.note, "RET (2004)");

        let gone = by_tag("(0008,0202)");
        assert!(gone.retired);
        assert!(gone.keyword.is_empty() && gone.vr.is_empty() && gone.vm.is_empty());

        let dicos = by_tag("(4010,0001)");
        assert!(!dicos.retired);
        assert_eq!(dicos.note, "DICOS");

        assert_eq!(by_tag("(FFFE,E000)").vr, Vec::<String>::new());
        assert_eq!(by_tag("(60xx,3000)").vr, ["OB", "OW"]);
    }

    #[test]
    fn a_row_with_the_wrong_number_of_cells_is_an_error() {
        let broken = PS3_6.replace(r#"<td><para xml:id="g5">DICOS</para></td>"#, "");
        let doc = Document::parse(&broken).unwrap();
        let error = element_rows(&doc, "2026c", "6-1").unwrap_err();
        assert!(error.contains("5 cells"), "{error}");
    }

    #[test]
    fn the_elements_dataset_joins_tables_6_1_7_1_8_1_and_9_1() {
        let dataset = elements_dataset(&doc(), "2026c").unwrap();
        assert_eq!(dataset.dataset, "elements");
        assert_eq!(dataset.tables, ["6-1", "7-1", "8-1", "9-1"]);
        assert_eq!(dataset.rows.len(), 10);
        let tables: Vec<&str> = dataset.rows.iter().map(|e| e.table.as_str()).collect();
        assert_eq!(&tables[6..], ["6-1", "7-1", "8-1", "9-1"]);
        assert_eq!(dataset.rows[7].keyword, "TransferSyntaxUID");
        assert_eq!(dataset.rows[8].xml_id, "p_drs");
        let current = &dataset.rows[9];
        assert_eq!(current.tag, "(0006,0001)");
        assert_eq!(current.keyword, "CurrentFrameFunctionalGroupsSequence");
        assert_eq!(current.vr, ["SQ"]);
        assert_eq!(current.xml_id, "p_cffg");
    }

    #[test]
    fn a_dataset_that_breaks_its_schema_is_not_produced() {
        let broken = PS3_6.replace(">DS<", ">D5<");
        let doc = Document::parse(&broken).unwrap();
        assert!(elements_dataset(&doc, "2026c").is_err());
    }

    #[test]
    fn uid_rows_carry_uid_name_kind_and_source() {
        let rows = uid_rows(&doc(), "2026c").unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0],
            Uid {
                uid: "1.2.840.10008.1.1".into(),
                name: "Verification SOP Class".into(),
                keyword: "Verification".into(),
                kind: UidKind::SopClass,
                uid_type: "SOP Class".into(),
                retired: false,
                edition: "2026c".into(),
                table: "A-1".into(),
                xml_id: "u_ver".into(),
            }
        );
        assert_eq!(rows[1].uid, "1.2.840.10008.1.2.1");
        assert_eq!(rows[1].kind, UidKind::TransferSyntax);
        assert_eq!(rows[2].keyword, "DetachedPatientManagement");
        assert!(rows[2].retired);
        assert_eq!(rows[3].kind, UidKind::Other);
        assert_eq!(rows[3].uid_type, "Meta SOP Class");
    }

    #[test]
    fn the_uids_dataset_follows_its_schema() {
        let dataset = uids_dataset(&doc(), "2026c").unwrap();
        assert_eq!(dataset.tables, ["A-1"]);
        assert_eq!(dataset.violations(), Vec::<String>::new());
    }

    #[test]
    fn dataset_json_has_one_row_per_line_and_reads_back() {
        let dataset = uids_dataset(&doc(), "2026c").unwrap();
        let json = dataset_json(&dataset).unwrap();
        let row_lines = json.lines().filter(|l| l.starts_with("    {")).count();
        assert_eq!(row_lines, dataset.rows.len());
        assert!(json.ends_with("  ]\n}\n"));
        let back: Dataset<Uid> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, dataset);
    }

    fn element(tag: &str, keyword: &str, vm: &str) -> Element {
        Element {
            tag: tag.into(),
            keyword: keyword.into(),
            name: String::new(),
            vr: Vec::new(),
            vm: vm.into(),
            retired: false,
            note: String::new(),
            edition: "2026c".into(),
            table: "6-1".into(),
            xml_id: "x".into(),
        }
    }

    fn attribute(tag: &str, keyword: &str, vm: &str) -> CrossCheckAttribute {
        CrossCheckAttribute {
            tag: tag.into(),
            keyword: keyword.into(),
            vm: vm.into(),
        }
    }

    #[test]
    fn innolitics_attributes_are_read_by_tag_keyword_and_vm() {
        let json = r#"[
            {"tag":"(60XX,3000)","keyword":"OverlayData","valueMultiplicity":"1","valueRepresentation":"OB or OW"},
            {"tag":"(0008,0202)","keyword":"","valueMultiplicity":null}
        ]"#;
        assert_eq!(
            cross_check_attributes(json).unwrap(),
            [
                attribute("(60XX,3000)", "OverlayData", "1"),
                attribute("(0008,0202)", "", ""),
            ]
        );
        assert!(cross_check_attributes(r#"[{"keyword":"PatientName"}]"#).is_err());
        assert!(cross_check_attributes(r#"[{"tag":7}]"#).is_err());
        assert!(cross_check_attributes(r#"{"rows":[]}"#).is_err());
        assert!(cross_check_attributes("not json").is_err());
    }

    #[test]
    fn innolitics_sop_classes_are_read_by_id() {
        let json =
            r#"[{"name":"RT Plan Storage","id":"1.2.840.10008.5.1.4.1.1.481.5","ciod":"RT Plan"}]"#;
        assert_eq!(
            cross_check_sop_classes(json).unwrap(),
            ["1.2.840.10008.5.1.4.1.1.481.5"]
        );
        assert!(cross_check_sop_classes(r#"[{"name":"No UID"}]"#).is_err());
    }

    #[test]
    fn tags_are_compared_without_regard_to_case() {
        let ours = [element("(60xx,3000)", "OverlayData", "1")];
        let check = check_elements(&ours, &[attribute("(60XX,3000)", "OverlayData", "1")]);
        assert_eq!(check.missing, Vec::<String>::new());
        assert_eq!(check.extra, Vec::<String>::new());
        assert!(check.passes());
    }

    #[test]
    fn the_elements_check_reports_each_difference() {
        let ours = [
            element("(0006,0001)", "CurrentFrameFunctionalGroupsSequence", "1"),
            element("(0008,001D)", "SensitiveContentCodeSequence", "1"),
            element("(003A,0320)", "NewName", "1"),
            element("(0010,0010)", "PatientName", "1"),
        ];
        let theirs = [
            attribute("(0006,0001)", "CurrentFrameFunctionalGroupsSequence", "1"),
            attribute("(003A,0320)", "OldName", "1"),
            attribute("(0010,0010)", "PatientName", "1-n"),
            attribute("(0010,0020)", "PatientID", "1"),
        ];
        let check = check_elements(&ours, &theirs);
        assert_eq!((check.ours, check.theirs), (4, 4));
        assert_eq!(check.missing, ["(0010,0020)"]);
        assert_eq!(check.extra, ["(0008,001D)"]);
        assert_eq!(
            check.vm_differs,
            [("(0010,0010)".into(), "1".into(), "1-n".into())]
        );
        assert_eq!(
            check.keyword_differs,
            [("(003A,0320)".into(), "NewName".into(), "OldName".into())]
        );
        assert!(!check.passes());
    }

    #[test]
    fn extra_tags_and_renamed_keywords_do_not_fail_the_elements_check() {
        let ours = [
            element("(0008,001D)", "SensitiveContentCodeSequence", "1"),
            element("(003A,0320)", "NewName", "1"),
        ];
        let check = check_elements(&ours, &[attribute("(003A,0320)", "OldName", "1")]);
        assert!(check.passes());
        let missing = check_elements(&[], &[attribute("(0010,0010)", "PatientName", "1")]);
        assert!(!missing.passes());
    }

    #[test]
    fn the_uids_check_needs_every_innolitics_sop_class() {
        let uids = uids_dataset(&doc(), "2026c").unwrap().rows;
        let verification = "1.2.840.10008.1.1".to_owned();
        let check = check_uids(&uids, std::slice::from_ref(&verification));
        assert_eq!((check.ours, check.theirs), (2, 1));
        assert!(check.passes());

        let check = check_uids(
            &uids,
            &[
                verification,
                "1.2.840.10008.9.9".into(),
                "1.2.840.10008.1.2.1".into(),
            ],
        );
        assert_eq!(check.missing, ["1.2.840.10008.9.9"]);
        assert_eq!(check.not_sop_class, ["1.2.840.10008.1.2.1"]);
        assert!(!check.passes());
    }
}
