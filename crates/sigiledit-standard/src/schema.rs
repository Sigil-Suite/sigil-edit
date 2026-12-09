// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The schema of the bundled datasets: the row types, the file that holds
//! each dataset, the edition pin, and the rules every row must follow.
//!
//! The row types are read with unknown fields refused, so a file that does
//! not have exactly these fields does not load. [`Dataset::violations`] then
//! checks what the types cannot: formats, allowed values and uniqueness.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::tag::TagPattern;

/// The value representations of PS3.5 Table 6.2-1.
pub const VRS: [&str; 34] = [
    "AE", "AS", "AT", "CS", "DA", "DS", "DT", "FD", "FL", "IS", "LO", "LT", "OB", "OD", "OF", "OL",
    "OV", "OW", "PN", "SH", "SL", "SQ", "SS", "ST", "SV", "TM", "UC", "UI", "UL", "UN", "UR", "US",
    "UT", "UV",
];

/// The PS3.6 tables the `elements` dataset is drawn from: data elements,
/// file meta elements, directory structuring elements and dynamic RTP
/// payload elements.
pub const ELEMENT_TABLES: [&str; 4] = ["6-1", "7-1", "8-1", "9-1"];

/// The PS3.6 table the `uids` dataset is drawn from.
pub const UID_TABLE: &str = "A-1";

/// The PS3.4 table the `sop_classes` dataset is drawn from: the Standard
/// SOP Classes of the Storage Service Class.
pub const SOP_CLASS_TABLE: &str = "B.5-1";

/// The PS3.15 table the `deid` dataset is drawn from: the attributes of the
/// Application Level Confidentiality Profile and its options.
pub const DEID_TABLE: &str = "E.1-1";

/// The action codes of PS3.15 Table E.1-1a, which Table E.1-1 uses.
pub const DEID_ACTIONS: [&str; 11] = [
    "D", "Z", "X", "K", "C", "U", "Z/D", "X/Z", "X/D", "X/Z/D", "X/Z/U*",
];

/// The values of the Retired and In Std. Comp. IOD columns of Table E.1-1.
pub const DEID_FLAGS: [&str; 2] = ["Y", "N"];

/// The tag Table E.1-1 writes for its row of private attributes, which is
/// not a tag.
pub const DEID_PRIVATE_TAG: &str = "(gggg,eeee) where gggg is odd";

/// The Types an attribute can have in a module or macro table (PS3.5 7.4).
pub const ATTRIBUTE_TYPES: [&str; 5] = ["1", "1C", "2", "2C", "3"];

/// The usages a module can have in an IOD (PS3.3 A.1.3): mandatory,
/// conditional or user option.
pub const USAGES: [&str; 3] = ["M", "C", "U"];

/// The PS3.5 table the hand-coded `vr` rules follow: the DICOM Value
/// Representations.
pub const VR_TABLE: &str = "6.2-1";

/// The PS3.3 tables of Specific Character Set (0008,0005) Defined Terms the
/// hand-coded `charsets` rules follow: single-byte sets without and with code
/// extensions, multi-byte sets with code extensions, and multi-byte sets
/// without them.
pub const CHARSET_TABLES: [&str; 4] = ["C.12-2", "C.12-3", "C.12-4", "C.12-5"];

/// The edition of the Standard the datasets were extracted from, and a
/// SHA-256 of each DocBook XML part they were built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    /// The edition, such as `2026c`.
    pub edition: String,
    /// The address of that edition's DocBook folder.
    pub source: String,
    /// Each XML part used.
    pub parts: Vec<PinnedPart>,
}

/// One DocBook XML part the datasets were built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedPart {
    /// The part, such as `PS3.6`.
    pub part: String,
    /// The file's path below the edition's DocBook folder, such as
    /// `part06/part06.xml`.
    pub path: String,
    /// The SHA-256 of the file, as 64 lower-case hexadecimal digits.
    pub sha256: String,
}

impl Pin {
    /// The pinned edition's folder on dicom.nema.org, ending in `/`: the
    /// source without `source/docbook/`, or else built from the edition.
    /// Every link to the Standard starts here.
    pub fn base_url(&self) -> String {
        match self.source.strip_suffix("source/docbook/") {
            Some(base) if base.ends_with(&format!("/{}/", self.edition)) => base.to_owned(),
            _ => format!("https://dicom.nema.org/medical/dicom/{}/", self.edition),
        }
    }

    /// Every way this pin breaks the schema, one message each.
    pub fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_edition(&self.edition) {
            found.push(format!("the edition {:?} is not like 2026c", self.edition));
        }
        if !self.source.starts_with("https://") || !self.source.contains(&self.edition) {
            found.push(format!(
                "the source {:?} is not an https address of edition {}",
                self.source, self.edition
            ));
        }
        if self.parts.is_empty() {
            found.push("no part is pinned".to_owned());
        }
        for part in &self.parts {
            if !is_sha256(&part.sha256) {
                found.push(format!(
                    "{}: {:?} is not a SHA-256 in lower-case hex",
                    part.part, part.sha256
                ));
            }
            if !part.path.ends_with(".xml")
                || part.path.starts_with('/')
                || part.path.contains("..")
            {
                found.push(format!(
                    "{}: {:?} is not a relative path to an XML file",
                    part.part, part.path
                ));
            }
        }
        found
    }
}

/// One bundled dataset, as stored in its JSON file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dataset<Row> {
    /// The dataset's name, such as `elements`.
    pub dataset: String,
    /// The edition every row was extracted from.
    pub edition: String,
    /// The part of the Standard the rows come from, such as `PS3.6`.
    pub part: String,
    /// The tables of that part the rows come from.
    pub tables: Vec<String>,
    /// The rows, in the order the tables give them.
    pub rows: Vec<Row>,
}

/// A row that can be checked against the schema.
pub trait Row {
    /// The edition the row is stamped with.
    fn edition(&self) -> &str;
    /// The table the row comes from.
    fn table(&self) -> &str;
    /// The row's key, which is unique in its dataset.
    fn key(&self) -> String;
    /// Every way the row breaks the schema on its own, one message each.
    fn violations(&self) -> Vec<String>;
}

impl<R: Row> Dataset<R> {
    /// Every way this dataset breaks the schema, one message each: the rows'
    /// own violations, rows stamped with another edition or table, and
    /// repeated keys. An empty list means the dataset is sound.
    pub fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_edition(&self.edition) {
            found.push(format!("the edition {:?} is not like 2026c", self.edition));
        }
        if self.rows.is_empty() {
            found.push(format!("the {} dataset has no rows", self.dataset));
        }
        let mut keys = HashSet::new();
        for row in &self.rows {
            let key = row.key();
            for message in row.violations() {
                found.push(format!("{key}: {message}"));
            }
            if row.edition() != self.edition {
                found.push(format!(
                    "{key}: stamped with edition {:?}, not {:?}",
                    row.edition(),
                    self.edition
                ));
            }
            if !self.tables.iter().any(|t| t == row.table()) {
                found.push(format!(
                    "{key}: from table {:?}, which the dataset does not list",
                    row.table()
                ));
            }
            if !keys.insert(key.clone()) {
                found.push(format!("{key}: appears more than once"));
            }
        }
        found
    }
}

/// One data element of PS3.6 Table 6-1, 7-1, 8-1 or 9-1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Element {
    /// The tag as PS3.6 writes it, `(gggg,eeee)`, with `x` for a digit of a
    /// repeating group or element.
    pub tag: String,
    /// The keyword, such as `GantryAngle`. Empty only for some retired rows.
    pub keyword: String,
    /// The name, such as `Gantry Angle`. Empty only for some retired rows.
    pub name: String,
    /// The VR, or the VRs the element may take (`US or SS` is two). Empty for
    /// the item and delimitation tags, which have no VR, and for some retired
    /// rows.
    pub vr: Vec<String>,
    /// The VM as PS3.6 writes it: `1`, `1-n`, `2-2n`, `1-n or 1`.
    pub vm: String,
    /// Whether the element is retired.
    pub retired: bool,
    /// The last column of the table as written, such as `RET (2004)`,
    /// `DICOS` or `DICONDE`. Empty for most rows.
    pub note: String,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The PS3.6 table the row comes from, such as `6-1`.
    pub table: String,
    /// The `xml:id` of the row's tag cell in the DocBook source, which links
    /// the row back to the Standard.
    pub xml_id: String,
}

impl Element {
    /// The tag as a pattern, or `None` if it is malformed.
    pub fn tag_pattern(&self) -> Option<TagPattern> {
        TagPattern::parse(&self.tag)
    }
}

impl Row for Element {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    fn key(&self) -> String {
        self.tag.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        let pattern = self.tag_pattern();
        if pattern.is_none()
            || self
                .tag
                .contains(|c: char| c.is_ascii_lowercase() && c != 'x')
        {
            found.push(format!(
                "the tag {:?} is not (gggg,eeee) in upper-case hex",
                self.tag
            ));
        }
        if !self.keyword.is_empty() && !is_identifier(&self.keyword) {
            found.push(format!(
                "the keyword {:?} is not an identifier",
                self.keyword
            ));
        }
        if !is_clean_text(&self.name) {
            found.push(format!("the name {:?} has stray spaces", self.name));
        }
        for vr in &self.vr {
            if !VRS.contains(&vr.as_str()) {
                found.push(format!("{vr:?} is not a VR"));
            }
        }
        if !self.vm.is_empty() && !is_vm(&self.vm) {
            found.push(format!("the VM {:?} is not a value multiplicity", self.vm));
        }
        if self.retired != self.note.starts_with("RET") {
            found.push(format!(
                "retired is {} but the note is {:?}",
                self.retired, self.note
            ));
        }
        // Only retired rows may lack a keyword, name, VR or VM; the item and
        // delimitation tags of group FFFE have no VR.
        let is_item = pattern.is_some_and(|p| crate::tag::group(p.value) == 0xFFFE);
        if !self.retired {
            if self.keyword.is_empty() || self.name.is_empty() || self.vm.is_empty() {
                found.push("a current element lacks its keyword, name or VM".to_owned());
            }
            if self.vr.is_empty() && !is_item {
                found.push("a current element lacks its VR".to_owned());
            }
        }
        if !ELEMENT_TABLES.contains(&self.table.as_str()) {
            found.push(format!("{:?} is not a table of elements", self.table));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// What a UID of PS3.6 Table A-1 identifies, in the three kinds SigilEdit
/// tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UidKind {
    /// A SOP Class.
    SopClass,
    /// A Transfer Syntax.
    TransferSyntax,
    /// Anything else: well-known instances, coding schemes, meta SOP classes,
    /// application context names and so on.
    Other,
}

impl UidKind {
    /// The kind for a UID Type as Table A-1 writes it.
    pub fn from_uid_type(uid_type: &str) -> Self {
        match uid_type {
            "SOP Class" => Self::SopClass,
            "Transfer Syntax" => Self::TransferSyntax,
            _ => Self::Other,
        }
    }
}

/// One UID of PS3.6 Table A-1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Uid {
    /// The UID, such as `1.2.840.10008.5.1.4.1.1.481.5`.
    pub uid: String,
    /// The name, such as `RT Plan Storage`.
    pub name: String,
    /// The keyword, such as `RTPlanStorage`. Empty for a few rows.
    pub keyword: String,
    /// SOP Class, Transfer Syntax or other.
    pub kind: UidKind,
    /// The UID Type as Table A-1 writes it, such as `Well-known SOP Instance`.
    #[serde(rename = "type")]
    pub uid_type: String,
    /// Whether the UID is retired: the Standard marks its name `(Retired)`.
    pub retired: bool,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The PS3.6 table the row comes from: `A-1`.
    pub table: String,
    /// The `xml:id` of the row's UID cell in the DocBook source, which links
    /// the row back to the Standard.
    pub xml_id: String,
}

impl Row for Uid {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    fn key(&self) -> String {
        self.uid.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_uid(&self.uid) {
            found.push(format!("{:?} is not a UID", self.uid));
        }
        if self.name.is_empty() || !is_clean_text(&self.name) {
            found.push(format!(
                "the name {:?} is empty or has stray spaces",
                self.name
            ));
        }
        if !self.keyword.is_empty() && !is_identifier(&self.keyword) {
            found.push(format!(
                "the keyword {:?} is not an identifier",
                self.keyword
            ));
        }
        if self.uid_type.is_empty() || !is_clean_text(&self.uid_type) {
            found.push(format!(
                "the type {:?} is empty or has stray spaces",
                self.uid_type
            ));
        }
        if self.kind != UidKind::from_uid_type(&self.uid_type) {
            found.push(format!(
                "the kind {:?} does not follow from the type {:?}",
                self.kind, self.uid_type
            ));
        }
        if self.retired != self.name.ends_with("(Retired)") {
            found.push(format!(
                "retired is {} but the name is {:?}",
                self.retired, self.name
            ));
        }
        if self.table != UID_TABLE {
            found.push(format!("{:?} is not the UID table", self.table));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// What a row of a PS3.3 module or macro table is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleRowKind {
    /// An attribute, with its tag and Type.
    Attribute,
    /// An `Include Table …` row, which brings in the rows of a macro table at
    /// its depth.
    Include,
}

/// One row of a PS3.3 module or macro table: an attribute or a macro
/// include. Includes are kept as rows of their own and expanded when a
/// module is looked up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleAttribute {
    /// Whether the row is an attribute or an include.
    pub kind: ModuleRowKind,
    /// The nesting depth: the number of `>` before the name.
    pub depth: u32,
    /// The tags of the enclosing sequences in this table, outermost first,
    /// as the table writes them. Its length is `depth`.
    pub path: Vec<String>,
    /// The attribute's tag, such as `(300A,011E)`. Empty on an include.
    pub tag: String,
    /// The attribute's name as written, without the `>` markers, such as
    /// `Gantry Angle`; for an include, the include's text, such as
    /// `Include Table 10-11 “SOP Instance Reference Macro Attributes”`.
    pub name: String,
    /// The Type: `1`, `1C`, `2`, `2C` or `3`. Empty on an include and in a
    /// table without a Type column.
    #[serde(rename = "type")]
    pub attribute_type: String,
    /// The included table's label, such as `10-11`. Empty on an attribute.
    pub include: String,
    /// The number of the PS3.16 context group the row names first, such as
    /// `7458` on an include that sets a Baseline CID. Empty if none.
    pub cid: String,
    /// 1, or 2, 3 … for a repeat of a row with the same key in one table.
    pub occurrence: u32,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The label of the module or macro table, such as `C.8-50`.
    pub table: String,
    /// The `xml:id` of the row's first cell in the DocBook source.
    pub xml_id: String,
}

impl ModuleAttribute {
    /// The tags from the table's top level to this attribute: `path`, then
    /// `tag`. Just `path` on an include.
    pub fn full_path(&self) -> Vec<&str> {
        let mut full: Vec<&str> = self.path.iter().map(String::as_str).collect();
        if !self.tag.is_empty() {
            full.push(&self.tag);
        }
        full
    }
}

/// `#n` for a repeated row, nothing for the first.
fn occurrence_suffix(occurrence: u32) -> String {
    if occurrence > 1 {
        format!("#{occurrence}")
    } else {
        String::new()
    }
}

impl Row for ModuleAttribute {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `table|path…/tag` for an attribute, such as
    /// `C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)`, and
    /// `table|path…|include:label` for an include (`table|include:label` at
    /// the top level), with `#n` for a repeat.
    fn key(&self) -> String {
        let suffix = occurrence_suffix(self.occurrence);
        match self.kind {
            ModuleRowKind::Attribute => {
                format!("{}|{}{suffix}", self.table, self.full_path().join("/"))
            }
            ModuleRowKind::Include if self.path.is_empty() => {
                format!("{}|include:{}{suffix}", self.table, self.include)
            }
            ModuleRowKind::Include => format!(
                "{}|{}|include:{}{suffix}",
                self.table,
                self.path.join("/"),
                self.include
            ),
        }
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if self.depth as usize != self.path.len() {
            found.push(format!(
                "depth {} but a path of {} tags",
                self.depth,
                self.path.len()
            ));
        }
        for tag in &self.path {
            if !is_tag(tag) {
                found.push(format!("the path tag {tag:?} is not (gggg,eeee)"));
            }
        }
        match self.kind {
            ModuleRowKind::Attribute => {
                if !is_tag(&self.tag) {
                    found.push(format!("the tag {:?} is not (gggg,eeee)", self.tag));
                }
                if !self.attribute_type.is_empty()
                    && !ATTRIBUTE_TYPES.contains(&self.attribute_type.as_str())
                {
                    found.push(format!("{:?} is not a Type", self.attribute_type));
                }
                if !self.include.is_empty() {
                    found.push("an attribute row names an include".to_owned());
                }
            }
            ModuleRowKind::Include => {
                if !self.tag.is_empty() || !self.attribute_type.is_empty() {
                    found.push("an include row has a tag or a Type".to_owned());
                }
                if !is_table_label(&self.include) {
                    found.push(format!("{:?} is not a table label", self.include));
                }
            }
        }
        if self.name.is_empty() || !is_clean_text(&self.name) {
            found.push(format!(
                "the name {:?} is empty or has stray spaces",
                self.name
            ));
        }
        if !self.cid.bytes().all(|b| b.is_ascii_digit()) {
            found.push(format!("the CID {:?} is not a number", self.cid));
        }
        if self.occurrence == 0 {
            found.push("the occurrence is 0".to_owned());
        }
        if !is_table_label(&self.table) {
            found.push(format!("{:?} is not a table label", self.table));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// Where a row of the `iods` dataset comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IodRowKind {
    /// A module of the IOD's module table.
    Module,
    /// A functional group macro of a multi-frame IOD's functional group
    /// macro table.
    FunctionalGroup,
}

/// One module, or functional group macro, of a PS3.3 Annex A IOD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Iod {
    /// The label of the IOD's module table, such as `A.20.3-1`, which
    /// identifies the IOD.
    pub iod: String,
    /// The IOD's name, the module table's title without ` IOD Modules`, such
    /// as `RT Plan`.
    pub iod_name: String,
    /// The Information Entity, such as `Series`. Empty for a functional
    /// group macro.
    pub ie: String,
    /// The module or macro name as the table writes it, such as `RT Beams`.
    pub module: String,
    /// The label of the module's attribute table, such as `C.8-50`.
    pub module_table: String,
    /// `M`, `C` or `U`. The text after the letter, the condition of a `C`
    /// module or any restriction the table adds to an `M` or `U` one, is
    /// quoted from the Standard, so it is kept in the text folder
    /// (`text/iod_conditions.json`, keyed by this row's key), not here.
    pub usage: String,
    /// Whether the row is a module or a functional group macro.
    pub kind: IodRowKind,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The table the row comes from: the IOD's module table, or its
    /// functional group macro table, such as `A.36-2`.
    pub table: String,
    /// The `xml:id` of the row's module cell in the DocBook source.
    pub xml_id: String,
}

impl Row for Iod {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `iod|module_table`.
    fn key(&self) -> String {
        format!("{}|{}", self.iod, self.module_table)
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        for (what, label) in [
            ("IOD", &self.iod),
            ("module", &self.module_table),
            ("source", &self.table),
        ] {
            if !is_table_label(label) {
                found.push(format!("the {what} table {label:?} is not a table label"));
            }
        }
        for (what, text) in [("IOD name", &self.iod_name), ("module", &self.module)] {
            if text.is_empty() || !is_clean_text(text) {
                found.push(format!("the {what} {text:?} is empty or has stray spaces"));
            }
        }
        if !is_clean_text(&self.ie) {
            found.push("the IE has stray spaces".to_owned());
        }
        match self.kind {
            IodRowKind::Module => {
                if self.ie.is_empty() {
                    found.push("a module row has no IE".to_owned());
                }
                if self.table != self.iod {
                    found.push(format!(
                        "a module row comes from {:?}, not its IOD table",
                        self.table
                    ));
                }
            }
            IodRowKind::FunctionalGroup => {
                if !self.ie.is_empty() {
                    found.push("a functional group row has an IE".to_owned());
                }
                if self.table == self.iod {
                    found.push("a functional group row comes from the IOD table".to_owned());
                }
            }
        }
        if !USAGES.contains(&self.usage.as_str()) {
            found.push(format!("{:?} is not a usage", self.usage));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// One Storage SOP Class of PS3.4 Table B.5-1, with its IOD and modality.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SopClass {
    /// The SOP Class UID, such as `1.2.840.10008.5.1.4.1.1.481.5`.
    pub uid: String,
    /// The SOP Class name, such as `RT Plan Storage`.
    pub name: String,
    /// The label of the IOD's module table in PS3.3, such as `A.20.3-1`.
    pub iod: String,
    /// The Modality (0008,0060) the IOD fixes, such as `RTPLAN`. Empty where
    /// the IOD fixes none.
    pub modality: String,
    /// The PS3.3 `xml:id` of the enumerated value the modality comes from.
    /// Empty exactly when the modality is.
    pub modality_xml_id: String,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The PS3.4 table the row comes from: `B.5-1`.
    pub table: String,
    /// The `xml:id` of the row's first cell in the DocBook source.
    pub xml_id: String,
}

impl Row for SopClass {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    fn key(&self) -> String {
        self.uid.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_uid(&self.uid) {
            found.push(format!("{:?} is not a UID", self.uid));
        }
        if self.name.is_empty() || !is_clean_text(&self.name) {
            found.push(format!(
                "the name {:?} is empty or has stray spaces",
                self.name
            ));
        }
        if !is_table_label(&self.iod) {
            found.push(format!("{:?} is not a table label", self.iod));
        }
        if !self.modality.is_empty() && !is_code_string(&self.modality) {
            found.push(format!("the modality {:?} is not a CS", self.modality));
        }
        if self.modality.is_empty() != self.modality_xml_id.is_empty()
            || (!self.modality_xml_id.is_empty() && !is_xml_id(&self.modality_xml_id))
        {
            found.push(format!(
                "the modality {:?} and its source {:?} do not go together",
                self.modality, self.modality_xml_id
            ));
        }
        if self.table != SOP_CLASS_TABLE {
            found.push(format!("{:?} is not the SOP class table", self.table));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// Whether the values a module table lists for an attribute are the only
/// ones allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueKind {
    /// An Enumerated Value: no other value is allowed.
    Enumerated,
    /// A Defined Term: the list may be extended.
    Defined,
}

/// One enumerated value or defined term of an attribute in a PS3.3 module
/// or macro table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttributeValue {
    /// The tags from the table's top level to the attribute, the attribute
    /// last: the `full_path` of its `modules` row.
    pub path: Vec<String>,
    /// 0 when the list applies to every value of the attribute, n when it
    /// applies to Value n only.
    pub position: u32,
    /// The value, such as `STATIC`.
    pub value: String,
    /// Enumerated value or defined term.
    pub kind: ValueKind,
    /// 1, or 2, 3 … for a repeat of a row with the same key.
    pub occurrence: u32,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The label of the module or macro table that holds the attribute.
    pub table: String,
    /// The `xml:id` of the value's entry in the DocBook source.
    pub xml_id: String,
}

impl Row for AttributeValue {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `table|path…/tag|position|value`, with `#n` for a repeat.
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}{}",
            self.table,
            self.path.join("/"),
            self.position,
            self.value,
            occurrence_suffix(self.occurrence)
        )
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if self.path.is_empty() {
            found.push("the path is empty".to_owned());
        }
        for tag in &self.path {
            if !is_tag(tag) {
                found.push(format!("the path tag {tag:?} is not (gggg,eeee)"));
            }
        }
        if self.value.is_empty() || !is_clean_text(&self.value) {
            found.push(format!(
                "the value {:?} is empty or has stray spaces",
                self.value
            ));
        }
        if self.occurrence == 0 {
            found.push("the occurrence is 0".to_owned());
        }
        if !is_table_label(&self.table) {
            found.push(format!("{:?} is not a table label", self.table));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// One of the option columns of PS3.15 Table E.1-1, in the table's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeidOption {
    /// Retain Safe Private Option.
    RetainSafePrivate,
    /// Retain UIDs Option.
    RetainUids,
    /// Retain Device Identity Option.
    RetainDeviceIdentity,
    /// Retain Institution Identity Option.
    RetainInstitutionIdentity,
    /// Retain Patient Characteristics Option.
    RetainPatientCharacteristics,
    /// Retain Longitudinal Temporal Information with Full Dates Option.
    RetainLongitudinalFullDates,
    /// Retain Longitudinal Temporal Information with Modified Dates Option.
    RetainLongitudinalModifiedDates,
    /// Clean Descriptors Option.
    CleanDescriptors,
    /// Clean Structured Content Option.
    CleanStructuredContent,
    /// Clean Graphics Option.
    CleanGraphics,
}

impl DeidOption {
    /// Every option, in the order of the table's columns.
    pub const ALL: [DeidOption; 10] = [
        Self::RetainSafePrivate,
        Self::RetainUids,
        Self::RetainDeviceIdentity,
        Self::RetainInstitutionIdentity,
        Self::RetainPatientCharacteristics,
        Self::RetainLongitudinalFullDates,
        Self::RetainLongitudinalModifiedDates,
        Self::CleanDescriptors,
        Self::CleanStructuredContent,
        Self::CleanGraphics,
    ];

    /// The option's column header as PS3.15 Table E.1-1 writes it, such as
    /// `Rtn. UIDs Opt.`.
    pub fn header(&self) -> &'static str {
        match self {
            Self::RetainSafePrivate => "Rtn. Safe Priv. Opt.",
            Self::RetainUids => "Rtn. UIDs Opt.",
            Self::RetainDeviceIdentity => "Rtn. Dev. Id. Opt.",
            Self::RetainInstitutionIdentity => "Rtn. Inst. Id. Opt.",
            Self::RetainPatientCharacteristics => "Rtn. Pat. Chars. Opt.",
            Self::RetainLongitudinalFullDates => "Rtn. Long. Full Dates Opt.",
            Self::RetainLongitudinalModifiedDates => "Rtn. Long. Modif. Dates Opt.",
            Self::CleanDescriptors => "Clean Desc. Opt.",
            Self::CleanStructuredContent => "Clean Struct. Cont. Opt.",
            Self::CleanGraphics => "Clean Graph. Opt.",
        }
    }
}

/// One row of PS3.15 Table E.1-1: an attribute and the action of the Basic
/// Application Level Confidentiality Profile and of each option on it, as
/// the table writes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeidRow {
    /// The attribute name as written, such as `Patient's Name`.
    pub name: String,
    /// The tag as written, such as `(0010,0010)` or `(60xx,3000)`, or
    /// [`DEID_PRIVATE_TAG`] for the row of private attributes.
    pub tag: String,
    /// The Retired column (from PS3.6): `Y` or `N`.
    pub retired: String,
    /// The In Std. Comp. IOD column (from PS3.3): `Y` or `N`.
    pub in_std_comp_iod: String,
    /// The Basic Profile's action code, such as `Z` or `X/Z/D`.
    pub basic: String,
    /// The Retain Safe Private Option's code; empty where the table is blank.
    pub retain_safe_private: String,
    /// The Retain UIDs Option's code; empty where the table is blank.
    pub retain_uids: String,
    /// The Retain Device Identity Option's code; empty where the table is
    /// blank.
    pub retain_device_identity: String,
    /// The Retain Institution Identity Option's code; empty where the table
    /// is blank.
    pub retain_institution_identity: String,
    /// The Retain Patient Characteristics Option's code; empty where the
    /// table is blank.
    pub retain_patient_characteristics: String,
    /// The Retain Longitudinal Temporal Information with Full Dates Option's
    /// code; empty where the table is blank.
    pub retain_longitudinal_full_dates: String,
    /// The Retain Longitudinal Temporal Information with Modified Dates
    /// Option's code; empty where the table is blank.
    pub retain_longitudinal_modified_dates: String,
    /// The Clean Descriptors Option's code; empty where the table is blank.
    pub clean_descriptors: String,
    /// The Clean Structured Content Option's code; empty where the table is
    /// blank.
    pub clean_structured_content: String,
    /// The Clean Graphics Option's code; empty where the table is blank.
    pub clean_graphics: String,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The PS3.15 table the row comes from: `E.1-1`.
    pub table: String,
    /// The `xml:id` of the row's attribute name cell in the DocBook source.
    pub xml_id: String,
}

impl DeidRow {
    /// The code in `option`'s column as the table writes it: empty where the
    /// table is blank, which means the Basic Profile's action applies. The
    /// Basic Profile's code is not filled in here.
    pub fn option(&self, option: DeidOption) -> &str {
        match option {
            DeidOption::RetainSafePrivate => &self.retain_safe_private,
            DeidOption::RetainUids => &self.retain_uids,
            DeidOption::RetainDeviceIdentity => &self.retain_device_identity,
            DeidOption::RetainInstitutionIdentity => &self.retain_institution_identity,
            DeidOption::RetainPatientCharacteristics => &self.retain_patient_characteristics,
            DeidOption::RetainLongitudinalFullDates => &self.retain_longitudinal_full_dates,
            DeidOption::RetainLongitudinalModifiedDates => &self.retain_longitudinal_modified_dates,
            DeidOption::CleanDescriptors => &self.clean_descriptors,
            DeidOption::CleanStructuredContent => &self.clean_structured_content,
            DeidOption::CleanGraphics => &self.clean_graphics,
        }
    }

    /// The tag as a pattern, or `None` for the row of private attributes.
    pub fn tag_pattern(&self) -> Option<TagPattern> {
        TagPattern::parse(&self.tag)
    }
}

impl Row for DeidRow {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// The tag as written.
    fn key(&self) -> String {
        self.tag.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_tag(&self.tag) && self.tag != DEID_PRIVATE_TAG {
            found.push(format!(
                "the tag {:?} is not (gggg,eeee) in upper-case hex",
                self.tag
            ));
        }
        if self.name.is_empty() || !is_clean_text(&self.name) {
            found.push(format!(
                "the name {:?} is empty or has stray spaces",
                self.name
            ));
        }
        for (what, value) in [
            ("retired", &self.retired),
            ("in_std_comp_iod", &self.in_std_comp_iod),
        ] {
            if !DEID_FLAGS.contains(&value.as_str()) {
                found.push(format!("{what} is {value:?}, not Y or N"));
            }
        }
        if !DEID_ACTIONS.contains(&self.basic.as_str()) {
            found.push(format!(
                "the basic profile's code {:?} is not an action code",
                self.basic
            ));
        }
        for option in DeidOption::ALL {
            let code = self.option(option);
            if !code.is_empty() && !DEID_ACTIONS.contains(&code) {
                found.push(format!(
                    "the {:?} code {code:?} is not an action code",
                    option.header()
                ));
            }
        }
        if self.table != DEID_TABLE {
            found.push(format!(
                "{:?} is not the de-identification table",
                self.table
            ));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// Where a hand-coded rule comes from in the Standard: the edition, the part
/// and the `xml:id` of the cell or paragraph it follows. The rules of
/// `rules/` carry one each, in the same form, so an edition diff can compare
/// them and the app can link each rule back to the Standard.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// The edition, such as `2026c`.
    pub edition: String,
    /// The part, such as `PS3.5`.
    pub part: String,
    /// The `xml:id` in that part's DocBook source.
    pub xml_id: String,
}

impl Source {
    /// Every way this citation breaks the schema for a rule that must come
    /// from `part`, one message each.
    pub fn violations(&self, part: &str) -> Vec<String> {
        let mut found = Vec::new();
        if !is_edition(&self.edition) {
            found.push(format!(
                "the source edition {:?} is not like 2026c",
                self.edition
            ));
        }
        if self.part != part {
            found.push(format!("cites {:?}, not {part}", self.part));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// What the maximum length of a VR's value is counted in, as PS3.5 Table
/// 6.2-1 words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LengthUnit {
    /// Characters (`chars maximum`): LO, LT, PN, SH and ST.
    Characters,
    /// Bytes (`bytes maximum` or `bytes fixed`).
    Bytes,
}

/// The characters a VR's value may hold, from the Character Repertoire
/// column of PS3.5 Table 6.2-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repertoire {
    /// AE: the Default Character Repertoire without the backslash and the
    /// control characters.
    ApplicationEntity,
    /// AS: `0`-`9`, `D`, `W`, `M`, `Y`.
    Age,
    /// CS: upper-case letters, `0`-`9`, space and `_`.
    CodeString,
    /// DA: `0`-`9`.
    Date,
    /// DS: `0`-`9`, `+`, `-`, `E`, `e`, `.` and space.
    DecimalString,
    /// DT: `0`-`9`, `+`, `-`, `.` and space.
    DateTime,
    /// IS: `0`-`9`, `+`, `-` and space.
    IntegerString,
    /// TM: `0`-`9`, `.` and space.
    Time,
    /// UI: `0`-`9` and `.`.
    Uid,
    /// UR: the characters RFC 3986 Section 2 allows in a URI, and trailing
    /// spaces.
    Uri,
    /// LO, PN, SH and UC: the Default Character Repertoire and the Specific
    /// Character Set, without the backslash and the control characters.
    String,
    /// LT, ST and UT: the Default Character Repertoire and the Specific
    /// Character Set, without the control characters other than TAB, LF, FF
    /// and CR.
    Text,
    /// The VRs with no text form.
    NotApplicable,
}

/// The form a VR's value must take, beyond its characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// AE: not only spaces.
    ApplicationEntity,
    /// AS: `nnnD`, `nnnW`, `nnnM` or `nnnY`.
    Age,
    /// CS: only the repertoire.
    CodeString,
    /// DA: `YYYYMMDD`, a real date.
    Date,
    /// DT: `YYYY[MM[DD[HH[MM[SS[.F{1-6}]]]]]][&ZZXX]`.
    DateTime,
    /// DS: a fixed or floating point number (ANSI X3.9).
    DecimalString,
    /// IS: an integer from -2³¹ to 2³¹-1.
    IntegerString,
    /// TM: `HH[MM[SS[.F{1-6}]]]`.
    Time,
    /// UI: dot-separated numbers without leading zeros.
    Uid,
    /// UR: only the repertoire, and no leading space.
    Uri,
    /// PN: at most three component groups of at most five components.
    PersonName,
    /// LO, LT, SH, ST, UC and UT: only the repertoire.
    Text,
    /// An unsigned binary integer of this many bits, typed as a decimal
    /// number.
    Unsigned(u32),
    /// A signed binary integer of this many bits, typed as a decimal number.
    Signed(u32),
    /// FL: an IEEE 754 single, typed as a finite decimal number.
    Float32,
    /// FD: an IEEE 754 double, typed as a finite decimal number.
    Float64,
    /// AT: a tag, typed as `(gggg,eeee)`, `gggg,eeee` or `ggggeeee`.
    Tag,
    /// OB, OD, OF, OL, OV, OW and UN: bytes with no text form.
    Binary,
    /// SQ: items, with no text form.
    Sequence,
}

/// What pads a value to an even length in a file, which is not part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Padding {
    /// A trailing space (20H).
    Space,
    /// A trailing NUL (00H): UI.
    Nul,
    /// Binary VRs, whose length is set by their unit.
    None,
}

/// The rule of one VR of PS3.5 Table 6.2-1: its length, characters and
/// form. Hand-coded in `rules/vr.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VrRule {
    /// The VR, such as `DS`.
    pub vr: String,
    /// Its name, such as `Decimal String`.
    pub name: String,
    /// The most a value may hold, in `length_unit`, or `None` where the
    /// table sets no maximum on one value (SQ and the binary numbers, whose
    /// size is `unit_size`). For PN it applies to each component group.
    pub max_length: Option<u64>,
    /// What `max_length` counts.
    pub length_unit: LengthUnit,
    /// The characters a value may hold.
    pub repertoire: Repertoire,
    /// The form a value must take.
    pub format: Format,
    /// The size in bytes of one unit of a binary value, whose length must be
    /// a multiple of it, such as 2 for OW and US. `None` for the text VRs and
    /// SQ.
    pub unit_size: Option<u32>,
    /// Whether a value may hold several values separated by `\`.
    pub multi_valued: bool,
    /// What pads the value in a file.
    pub padding: Padding,
    /// The PS3.5 table the rule follows: `6.2-1`.
    pub table: String,
    /// The VR's cell in that table.
    pub source: Source,
}

impl Row for VrRule {
    fn edition(&self) -> &str {
        &self.source.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// The VR.
    fn key(&self) -> String {
        self.vr.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !VRS.contains(&self.vr.as_str()) {
            found.push(format!("{:?} is not a VR", self.vr));
        }
        if self.name.is_empty() || !is_clean_text(&self.name) {
            found.push(format!(
                "the name {:?} is empty or has stray spaces",
                self.name
            ));
        }
        let binary = matches!(
            self.format,
            Format::Unsigned(_)
                | Format::Signed(_)
                | Format::Float32
                | Format::Float64
                | Format::Tag
                | Format::Binary
        );
        if binary != self.unit_size.is_some() {
            found.push("a unit size is set exactly for the binary VRs".to_owned());
        }
        if self.unit_size == Some(0) {
            found.push("the unit size is 0".to_owned());
        }
        if binary != (self.padding == Padding::None) && self.format != Format::Sequence {
            found.push("only the binary VRs and SQ have no padding".to_owned());
        }
        if (self.repertoire == Repertoire::NotApplicable)
            != (binary || self.format == Format::Sequence)
        {
            found.push("only the VRs with no text form lack a repertoire".to_owned());
        }
        if self.length_unit == LengthUnit::Characters && self.max_length.is_none() {
            found.push("a length in characters has no maximum".to_owned());
        }
        if self.table != VR_TABLE {
            found.push(format!("{:?} is not the VR table", self.table));
        }
        for message in self.source.violations("PS3.5") {
            found.push(message);
        }
        found
    }
}

/// The code element of ISO/IEC 2022 a character set is designated to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CodeElement {
    /// G0, invoked by the bytes 21H to 7EH.
    G0,
    /// G1, invoked by the bytes A1H to FEH (A0H to FFH for a 96-character
    /// set).
    G1,
}

/// The implementation that reads and writes one character set: a name in
/// `rules/charsets.json`, mapped to code in the crate's `charset` module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    /// ISO-IR 6, ISO 646 (ASCII).
    Ascii,
    /// ISO-IR 100, the upper half of ISO 8859-1.
    #[serde(rename = "iso_8859_1")]
    Iso8859_1,
    /// ISO-IR 101, the upper half of ISO 8859-2.
    #[serde(rename = "iso_8859_2")]
    Iso8859_2,
    /// ISO-IR 109, the upper half of ISO 8859-3.
    #[serde(rename = "iso_8859_3")]
    Iso8859_3,
    /// ISO-IR 110, the upper half of ISO 8859-4.
    #[serde(rename = "iso_8859_4")]
    Iso8859_4,
    /// ISO-IR 144, the upper half of ISO 8859-5.
    #[serde(rename = "iso_8859_5")]
    Iso8859_5,
    /// ISO-IR 127, the upper half of ISO 8859-6.
    #[serde(rename = "iso_8859_6")]
    Iso8859_6,
    /// ISO-IR 126, the upper half of ISO 8859-7 as first registered.
    #[serde(rename = "iso_8859_7")]
    Iso8859_7,
    /// ISO-IR 138, the upper half of ISO 8859-8 as first registered.
    #[serde(rename = "iso_8859_8")]
    Iso8859_8,
    /// ISO-IR 148, the upper half of ISO 8859-9.
    #[serde(rename = "iso_8859_9")]
    Iso8859_9,
    /// ISO-IR 203, the upper half of ISO 8859-15.
    #[serde(rename = "iso_8859_15")]
    Iso8859_15,
    /// ISO-IR 166, the upper half of TIS 620-2533.
    #[serde(rename = "tis_620")]
    Tis620,
    /// ISO-IR 13, the katakana half of JIS X 0201.
    #[serde(rename = "jis_x0201_katakana")]
    JisX0201Katakana,
    /// ISO-IR 14, the Roman half of JIS X 0201.
    #[serde(rename = "jis_x0201_romaji")]
    JisX0201Romaji,
    /// ISO-IR 87, JIS X 0208 kanji.
    #[serde(rename = "jis_x0208")]
    JisX0208,
    /// ISO-IR 159, JIS X 0212 supplementary kanji.
    #[serde(rename = "jis_x0212")]
    JisX0212,
    /// ISO-IR 149, KS X 1001 hangul and hanja.
    #[serde(rename = "ks_x1001")]
    KsX1001,
    /// ISO-IR 58, GB 2312.
    Gb2312,
    /// ISO-IR 192, Unicode in UTF-8.
    Utf8,
    /// GB 18030.
    Gb18030,
    /// GBK.
    Gbk,
}

impl Codec {
    /// Whether the set is one of the 94×94 sets of two bytes per character.
    pub fn is_double_byte(self) -> bool {
        matches!(
            self,
            Self::JisX0208 | Self::JisX0212 | Self::KsX1001 | Self::Gb2312
        )
    }

    /// Whether the set encodes a whole value on its own, without code
    /// elements: UTF-8, GB 18030 and GBK.
    pub fn is_whole_value(self) -> bool {
        matches!(self, Self::Utf8 | Self::Gb18030 | Self::Gbk)
    }
}

/// One character set a Defined Term designates: a row of PS3.3 Tables
/// C.12-2 to C.12-5.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Designation {
    /// The code element, or `None` for the sets of Table C.12-5, which have
    /// none.
    pub element: Option<CodeElement>,
    /// The ISO registration number as written, such as `ISO-IR 100`. Empty
    /// for the sets of Table C.12-5.
    pub iso_registration: String,
    /// The escape sequence as the Standard writes it, such as
    /// `ESC 02/13 04/01`. Empty for the terms without code extensions.
    pub escape_sequence: String,
    /// The implementation that reads and writes the set.
    pub codec: Codec,
}

impl Designation {
    /// The bytes of the escape sequence: `ESC 02/13 04/01` is 1BH 2DH 41H.
    /// `None` if it is empty or not written as `ESC` and column/row pairs.
    pub fn escape_bytes(&self) -> Option<Vec<u8>> {
        let mut words = self.escape_sequence.split(' ');
        if words.next() != Some("ESC") {
            return None;
        }
        let mut bytes = vec![0x1B];
        for word in words {
            let (column, row) = word.split_once('/')?;
            if column.len() != 2 || row.len() != 2 {
                return None;
            }
            let column: u8 = column.parse().ok()?;
            let row: u8 = row.parse().ok()?;
            if column > 7 || row > 15 {
                return None;
            }
            bytes.push(column << 4 | row);
        }
        (bytes.len() > 1).then_some(bytes)
    }
}

/// One Defined Term of Specific Character Set (0008,0005), from PS3.3
/// Tables C.12-2 to C.12-5, with the character sets it designates.
/// Hand-coded in `rules/charsets.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CharacterSetTerm {
    /// The Defined Term, such as `ISO_IR 100`. Empty for the default
    /// repertoire, which Table C.12-2 lists with the term `none`: it applies
    /// when (0008,0005) is absent or empty.
    pub term: String,
    /// The Character Set Description, such as `Latin alphabet No. 1`.
    pub description: String,
    /// Whether the term uses ISO 2022 code extensions (escape sequences).
    pub code_extensions: bool,
    /// The character sets, in the order the table lists them.
    pub designations: Vec<Designation>,
    /// The PS3.3 table the term is in, such as `C.12-2`.
    pub table: String,
    /// The term's cell in that table.
    pub source: Source,
}

/// The key of the default repertoire's row in `charsets`, whose term is
/// empty.
pub const DEFAULT_TERM_KEY: &str = "(default)";

impl Row for CharacterSetTerm {
    fn edition(&self) -> &str {
        &self.source.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// The term, or `(default)` for the default repertoire.
    fn key(&self) -> String {
        if self.term.is_empty() {
            DEFAULT_TERM_KEY.to_owned()
        } else {
            self.term.clone()
        }
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_clean_text(&self.term) {
            found.push(format!("the term {:?} has stray spaces", self.term));
        }
        if self.term.is_empty() && self.table != CHARSET_TABLES[0] {
            found.push("only Table C.12-2 has the default repertoire".to_owned());
        }
        if self.description.is_empty() || !is_clean_text(&self.description) {
            found.push(format!(
                "the description {:?} is empty or has stray spaces",
                self.description
            ));
        }
        if self.code_extensions != self.term.starts_with("ISO 2022 ") {
            found.push(format!(
                "code extensions is {}, but the term is {:?}",
                self.code_extensions, self.term
            ));
        }
        if self.designations.is_empty() {
            found.push("the term designates no character set".to_owned());
        }
        let whole = self.table == CHARSET_TABLES[3];
        for designation in &self.designations {
            let what = &designation.iso_registration;
            if designation.element.is_some() == whole {
                found.push(format!(
                    "{what}: only the sets of Table C.12-5 lack a code element"
                ));
            }
            if designation.codec.is_whole_value() != whole {
                found.push(format!(
                    "{what}: {:?} is not a codec of this table",
                    designation.codec
                ));
            }
            let registered = designation
                .iso_registration
                .strip_prefix("ISO-IR ")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if registered == whole {
                found.push(format!("{what:?} is not right for an ISO registration"));
            }
            if self.code_extensions != designation.escape_bytes().is_some() {
                found.push(format!(
                    "{what}: the escape sequence {:?} is not right for this term",
                    designation.escape_sequence
                ));
            }
        }
        if !CHARSET_TABLES.contains(&self.table.as_str()) {
            found.push(format!("{:?} is not a character set table", self.table));
        }
        for message in self.source.violations("PS3.3") {
            found.push(message);
        }
        found
    }
}

/// The definition text of one attribute row of a PS3.3 module or macro
/// table: its Attribute Description cell as plain text. It is keyed exactly
/// as the attribute's `modules` row, so each such row finds its description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    /// The tags from the table's top level to the attribute, the attribute
    /// last: the `full_path` of its `modules` row.
    pub path: Vec<String>,
    /// The `occurrence` of its `modules` row.
    pub occurrence: u32,
    /// The text, one entry per paragraph: a list item starts `- ` or `1. `,
    /// a value list entry is `TERM: text`, and a cross-reference is the text
    /// the Standard prints for it, such as `Section C.8.8.14.6`. Empty when
    /// the cell has no text.
    pub paragraphs: Vec<String>,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The label of the module or macro table that holds the attribute.
    pub table: String,
    /// The `xml:id` of the description cell's first paragraph in the
    /// DocBook source, or of the attribute's row if the cell has none.
    pub xml_id: String,
}

impl Row for Description {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `table|path…/tag`, with `#n` for a repeat: the key of the attribute's
    /// `modules` row.
    fn key(&self) -> String {
        format!(
            "{}|{}{}",
            self.table,
            self.path.join("/"),
            occurrence_suffix(self.occurrence)
        )
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if self.path.is_empty() {
            found.push("the path is empty".to_owned());
        }
        for tag in &self.path {
            if !is_tag(tag) {
                found.push(format!("the path tag {tag:?} is not (gggg,eeee)"));
            }
        }
        if self.occurrence == 0 {
            found.push("the occurrence is 0".to_owned());
        }
        for paragraph in &self.paragraphs {
            if paragraph.is_empty() || !is_clean_text(paragraph) {
                found.push(format!(
                    "the paragraph {paragraph:?} is empty or has stray spaces"
                ));
            }
        }
        if !is_table_label(&self.table) {
            found.push(format!("{:?} is not a table label", self.table));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// The section of PS3.3 that holds one module, macro or IOD table, so a
/// citation can name both: *PS3.3 C.7.1.1, Table C.7-1*. One row of the
/// `sections` dataset. The section's number and the table's label are
/// structured data, not text quoted from the Standard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableSection {
    /// The label of the table, such as `C.7-1`.
    pub table: String,
    /// The label of the nearest section that holds it, such as `C.7.1.1`.
    pub section: String,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The `xml:id` of the table in the DocBook source, such as
    /// `table_C.7-1`.
    pub xml_id: String,
}

impl Row for TableSection {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// The table's label.
    fn key(&self) -> String {
        self.table.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_table_label(&self.table) {
            found.push(format!("{:?} is not a table label", self.table));
        }
        if !is_section_label(&self.section) {
            found.push(format!("{:?} is not a section label", self.section));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// Whether `text` is the label of a section of a part of the Standard, such
/// as `C.7.1.1`, `10.15` or `C.7.6.4b`: a capital letter or a number, then
/// numbers, each separated by a dot, the last of which may end in lower-case
/// letters.
pub fn is_section_label(text: &str) -> bool {
    let number = |part: &str| {
        let digits = part.trim_end_matches(|c: char| c.is_ascii_lowercase());
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
    };
    let mut parts = text.split('.');
    let first = parts.next().unwrap_or_default();
    let first_ok = (first.len() == 1 && first.bytes().all(|b| b.is_ascii_uppercase()))
        || (!first.is_empty() && first.bytes().all(|b| b.is_ascii_digit()));
    first_ok && parts.all(number)
}

/// Text quoted from the DICOM Standard or the IHE-RO Technical Framework
/// that belongs to one row of a structured dataset or rules file: an IOD's
/// module condition, a condition rule's sentence or an IHE-RO
/// requirement's wording. Kept only in the crate's `text` folder, which is
/// left out of the public repository and compiled in only with the
/// `standard-text` feature; the row it belongs to has the same key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuotedText {
    /// The key of the row the text belongs to, such as
    /// `A.20.3-1|C.8-50` for an `iods` row or `TPPC:042` for an IHE-RO
    /// rule.
    pub key: String,
    /// The text as the document writes it, on one line.
    pub text: String,
    /// The edition of the row it belongs to.
    pub edition: String,
    /// The table of the row it belongs to.
    pub table: String,
}

impl Row for QuotedText {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    fn key(&self) -> String {
        self.key.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if self.key.is_empty() || !is_clean_text(&self.key) {
            found.push(format!(
                "the key {:?} is empty or has stray spaces",
                self.key
            ));
        }
        if self.text.is_empty() || !is_clean_text(&self.text) {
            found.push(format!(
                "the text {:?} is empty, more than one line or has stray spaces",
                self.text
            ));
        }
        found
    }
}

/// The names of the PS3.3 IODs whose modules' context groups are in the
/// `context_groups` dataset, as `iods` writes them: the RT IODs other than
/// the second-generation ones.
pub const RT_IODS: [&str; 9] = [
    "RT Image",
    "RT Dose",
    "RT Structure Set",
    "RT Plan",
    "RT Ion Plan",
    "RT Beams Treatment Record",
    "RT Brachy Treatment Record",
    "RT Treatment Summary Record",
    "RT Ion Beams Treatment Record",
];

/// What a row of a PS3.16 context group is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextGroupRowKind {
    /// A coded value: coding scheme designator, code value and code meaning.
    Code,
    /// An `Include CID n` row, which brings in every row of group n.
    Include,
    /// The one row of a group that lists no codes, such as CID 82, which is
    /// all of UCUM: a reference to it still finds the group.
    Unlisted,
}

/// One row of a PS3.16 context group: a coded value, an include of another
/// group, or the mark of a group that lists no codes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextGroupCode {
    /// Whether the row is a code, an include or an unlisted group.
    pub kind: ContextGroupRowKind,
    /// The group's number, such as `9583`.
    pub cid: String,
    /// The group's name, such as `RT Plan Radiotherapy Procedure Technique`.
    pub group: String,
    /// The group's Type: `Some(true)` for Extensible, `Some(false)` for
    /// Non-Extensible, and `None`, left out of the file, for a group whose
    /// section gives no Type, which only a group that lists no codes may do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensible: Option<bool>,
    /// The Coding Scheme Designator, such as `DCM`. Empty unless a code.
    pub scheme: String,
    /// The Code Value, such as `130102`. Empty unless a code.
    pub value: String,
    /// The Code Meaning. Empty unless a code.
    pub meaning: String,
    /// The number of the included group. Empty unless an include.
    pub include: String,
    /// 1, or 2, 3 … for a code the group lists again under the same scheme
    /// and value.
    pub occurrence: u32,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The label of the group's table, such as `CID 9583`; for a group that
    /// has none, the label of its section, which is the same.
    pub table: String,
    /// The `xml:id` of the row's first cell in the DocBook source; for an
    /// unlisted group, of its section.
    pub xml_id: String,
}

impl Row for ContextGroupCode {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `cid|scheme|value` for a code, with `#n` for a repeat;
    /// `cid|include:n` for an include; `cid|unlisted` for a group that lists
    /// no codes.
    fn key(&self) -> String {
        match self.kind {
            ContextGroupRowKind::Code => format!(
                "{}|{}|{}{}",
                self.cid,
                self.scheme,
                self.value,
                occurrence_suffix(self.occurrence)
            ),
            ContextGroupRowKind::Include => format!("{}|include:{}", self.cid, self.include),
            ContextGroupRowKind::Unlisted => format!("{}|unlisted", self.cid),
        }
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        let is_cid = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if !is_cid(&self.cid) {
            found.push(format!("the CID {:?} is not a number", self.cid));
        }
        if self.group.is_empty() || !is_clean_text(&self.group) {
            found.push(format!(
                "the group name {:?} is empty or has stray spaces",
                self.group
            ));
        }
        let code = [
            ("scheme", &self.scheme),
            ("value", &self.value),
            ("meaning", &self.meaning),
        ];
        match self.kind {
            ContextGroupRowKind::Code => {
                for (what, text) in code {
                    if text.is_empty() || !is_clean_text(text) {
                        found.push(format!("the {what} {text:?} is empty or has stray spaces"));
                    }
                }
                if !self.include.is_empty() {
                    found.push("a code row names an include".to_owned());
                }
            }
            ContextGroupRowKind::Include | ContextGroupRowKind::Unlisted => {
                if code.iter().any(|(_, text)| !text.is_empty()) {
                    found
                        .push("a row that is not a code has a scheme, value or meaning".to_owned());
                }
                let include = self.kind == ContextGroupRowKind::Include;
                if include && !is_cid(&self.include) {
                    found.push(format!(
                        "the included CID {:?} is not a number",
                        self.include
                    ));
                }
                if !include && !self.include.is_empty() {
                    found.push("an unlisted group names an include".to_owned());
                }
            }
        }
        if self.extensible.is_none() && self.kind != ContextGroupRowKind::Unlisted {
            found.push("a group that lists codes or includes gives no Type".to_owned());
        }
        if self.occurrence == 0 || (self.occurrence > 1 && self.kind != ContextGroupRowKind::Code) {
            found.push(format!("the occurrence {} is not right", self.occurrence));
        }
        if self.table.is_empty() || !is_clean_text(&self.table) || self.table.starts_with("table_")
        {
            found.push(format!("{:?} is not a table label", self.table));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// The names of the PS3.3 IODs whose 1C and 2C attributes are in the
/// `worklist_1c2c` dataset, as `iods` writes them: the objects whose
/// conditions requirement 8.7 has hand-coded.
pub const CONDITION_IODS: [&str; 8] = [
    "RT Plan",
    "RT Structure Set",
    "RT Dose",
    "CT Image",
    "MR Image",
    "Enhanced MR Image",
    "Positron Emission Tomography Image",
    "Nuclear Medicine Image",
];

/// The conditional Types, whose condition the Attribute Description states.
pub const CONDITIONAL_TYPES: [&str; 2] = ["1C", "2C"];

/// One 1C or 2C attribute of a scoped IOD at one place it can be: a row of a
/// module of the IOD, with the module's includes expanded. A macro row
/// included at several places is a row per place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorklistRow {
    /// The label of the IOD's module table, such as `A.20.3-1`.
    pub iod: String,
    /// The IOD's name as `iods` writes it, such as `RT Plan`.
    pub iod_name: String,
    /// The label of the module's (or functional group macro's) table in the
    /// IOD, such as `C.8-50`.
    pub module: String,
    /// Whether `module` is a module or a functional group macro.
    pub kind: IodRowKind,
    /// The tags from the module's top level to the attribute, the attribute
    /// last, through every include. For a functional group macro, from the
    /// functional group item.
    pub path: Vec<String>,
    /// `1C` or `2C`. The condition is in the attribute's description,
    /// which is quoted from the Standard and kept in the text folder: the
    /// `descriptions` row of the `modules` row whose `xml_id` this row
    /// gives.
    #[serde(rename = "type")]
    pub attribute_type: String,
    /// The `occurrence` of the attribute's `modules` row.
    pub occurrence: u32,
    /// The edition the row was extracted from.
    pub edition: String,
    /// The label of the table that defines the attribute: the module's own,
    /// or the macro's it comes from.
    pub table: String,
    /// The `xml:id` of the attribute's `modules` row: the first cell of its
    /// row in `table`.
    pub xml_id: String,
}

impl Row for WorklistRow {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `iod|module|path…/tag`, with `#n` for a repeat of the attribute's
    /// `modules` row.
    fn key(&self) -> String {
        format!(
            "{}|{}|{}{}",
            self.iod,
            self.module,
            self.path.join("/"),
            occurrence_suffix(self.occurrence)
        )
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        for (what, label) in [
            ("IOD", &self.iod),
            ("module", &self.module),
            ("defining", &self.table),
        ] {
            if !is_table_label(label) {
                found.push(format!("the {what} table {label:?} is not a table label"));
            }
        }
        if self.iod_name.is_empty() || !is_clean_text(&self.iod_name) {
            found.push(format!(
                "the IOD name {:?} is empty or has stray spaces",
                self.iod_name
            ));
        }
        if self.path.is_empty() {
            found.push("the path is empty".to_owned());
        }
        for tag in &self.path {
            if !is_tag(tag) {
                found.push(format!("the path tag {tag:?} is not (gggg,eeee)"));
            }
        }
        if !CONDITIONAL_TYPES.contains(&self.attribute_type.as_str()) {
            found.push(format!("{:?} is not 1C or 2C", self.attribute_type));
        }
        if self.occurrence == 0 {
            found.push("the occurrence is 0".to_owned());
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        found
    }
}

/// Whether a condition rule decides its condition from the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionStatus {
    /// The rule's expression decides the whole condition.
    Coded,
    /// The condition cannot be judged from the file, or not with the
    /// operations of [`Expr`]; the rule's reason says which part.
    NotCheckable,
}

/// How [`Expr::ValueCount`] compares the number of values with its count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    /// At least `count`.
    AtLeast,
    /// At most `count`.
    AtMost,
    /// Exactly `count`.
    Exactly,
}

/// The path anchor of the top-level data set.
pub const PATH_ROOT: &str = "/";
/// The path anchor of the item one level up.
pub const PATH_UP: &str = "..";

/// The expression of a coded condition, written in `rules/conditions.json`
/// as an object whose `op` names the operation.
///
/// A `path` is optional anchors followed by exactly one tag, `(gggg,eeee)`.
/// With no anchor the tag is in the item that holds the conditional
/// attribute (the top-level data set for a top-level attribute); each `..`
/// goes one item up; a single leading `/` starts from the top-level data
/// set. A path never goes down through a sequence: [`Expr::AnyItem`] does,
/// and its expression's paths start from each item. See
/// [`crate::condition::evaluate`] for what each operation means.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Expr {
    /// The attribute is in the data set or item, with or without a value.
    Present {
        /// The attribute.
        path: Vec<String>,
    },
    /// A value of the attribute is `value`.
    Equals {
        /// The attribute.
        path: Vec<String>,
        /// The value, without padding.
        value: String,
        /// 0 to match any value, n to match Value n only.
        position: u32,
    },
    /// The number of values of the attribute, or of items of a sequence,
    /// compared with `count`.
    ValueCount {
        /// The attribute.
        path: Vec<String>,
        /// How the number is compared.
        compare: Compare,
        /// The number compared with.
        count: u32,
    },
    /// Some item of the sequence makes `expr` true, its paths starting from
    /// that item.
    AnyItem {
        /// The sequence.
        path: Vec<String>,
        /// The expression each item is tried with.
        expr: Box<Expr>,
    },
    /// Every expression is true.
    And {
        /// At least two expressions.
        exprs: Vec<Expr>,
    },
    /// At least one expression is true.
    Or {
        /// At least two expressions.
        exprs: Vec<Expr>,
    },
    /// The expression is false.
    Not {
        /// The expression.
        expr: Box<Expr>,
    },
}

/// Where a path of an [`Expr`] starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// The top-level data set.
    Root,
    /// This many items up from the item that holds the conditional
    /// attribute; 0 is that item.
    Up(usize),
}

/// Reads a path of an [`Expr`]: where it starts and its tag (group in the
/// high 16 bits), or `None` if it is not anchors then one exact tag.
pub fn parse_path(path: &[String]) -> Option<(Anchor, u32)> {
    let (tag, anchors) = path.split_last()?;
    if !is_tag(tag) {
        return None;
    }
    let tag = TagPattern::parse(tag).filter(TagPattern::is_exact)?.value;
    match anchors {
        [root] if root == PATH_ROOT => Some((Anchor::Root, tag)),
        _ if anchors.iter().all(|a| a == PATH_UP) => Some((Anchor::Up(anchors.len()), tag)),
        _ => None,
    }
}

impl Expr {
    /// Every way this expression breaks the schema, one message each.
    pub fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        self.check(&mut found);
        found
    }

    fn check(&self, found: &mut Vec<String>) {
        let mut path = |path: &[String]| {
            if parse_path(path).is_none() {
                found.push(format!(
                    "the path {path:?} is not anchors (`/` or `..`) then one tag"
                ));
            }
        };
        match self {
            Self::Present { path: p } | Self::ValueCount { path: p, .. } => path(p),
            Self::Equals { path: p, value, .. } => {
                path(p);
                if value.is_empty() || !is_clean_text(value) {
                    found.push(format!("the value {value:?} is empty or has stray spaces"));
                }
            }
            Self::AnyItem { path: p, expr } => {
                path(p);
                expr.check(found);
            }
            Self::And { exprs } | Self::Or { exprs } => {
                if exprs.len() < 2 {
                    found.push(format!(
                        "an and or or has {} operand(s), not two or more",
                        exprs.len()
                    ));
                }
                for expr in exprs {
                    expr.check(found);
                }
            }
            Self::Not { expr } => expr.check(found),
        }
    }

    /// The most `..` anchors any path of the expression starts with, not
    /// counting the paths inside an [`Expr::AnyItem`], which start from its
    /// items. How far up from the conditional attribute's item it reaches.
    pub fn reach(&self) -> usize {
        let up = |path: &[String]| match parse_path(path) {
            Some((Anchor::Up(n), _)) => n,
            _ => 0,
        };
        match self {
            Self::Present { path } | Self::Equals { path, .. } | Self::ValueCount { path, .. } => {
                up(path)
            }
            // The items are one level below the item that holds the
            // sequence; from the top-level data set nothing is relative.
            Self::AnyItem { path, expr } => match parse_path(path) {
                Some((Anchor::Up(n), _)) => n.max((n + expr.reach()).saturating_sub(1)),
                _ => 0,
            },
            Self::And { exprs } | Self::Or { exprs } => {
                exprs.iter().map(Self::reach).max().unwrap_or(0)
            }
            Self::Not { expr } => expr.reach(),
        }
    }
}

/// The hand-coded rule for the condition of one 1C or 2C attribute row of
/// a PS3.3 module or macro table, wherever the table is included. Kept in
/// `rules/conditions.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConditionRule {
    /// The key of the attribute's `modules` row, such as
    /// `C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)`.
    pub id: String,
    /// The label of the table that defines the attribute, such as `C.8-50`.
    pub table: String,
    /// The attribute's row in that table: the `xml_id` of its `modules` row.
    /// The sentence or sentences of the Attribute Description that state
    /// the condition are quoted from the Standard, so they are kept in the
    /// text folder (`text/rule_conditions.json`, keyed by this rule's key),
    /// not here.
    pub source: Source,
    /// Whether the rule is coded or not checkable.
    pub status: ConditionStatus,
    /// The expression that decides the condition when the rule is coded;
    /// `null` when it is not checkable. Always written, never left out.
    #[serde(deserialize_with = "Option::deserialize")]
    pub expr: Option<Expr>,
    /// Why the rule is not checkable: the part of the condition that cannot
    /// be judged from the file or with the operations. Empty when coded.
    pub reason: String,
}

impl Row for ConditionRule {
    fn edition(&self) -> &str {
        &self.source.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// The `xml:id` the rule cites, so each attribute row has one rule.
    fn key(&self) -> String {
        self.source.xml_id.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_attribute_key(&self.id, &self.table) {
            found.push(format!(
                "the id {:?} is not the key of a {} attribute row",
                self.id, self.table
            ));
        }
        if !is_table_label(&self.table) {
            found.push(format!("{:?} is not a table label", self.table));
        }
        status_violations(self.status, self.expr.as_ref(), &self.reason, &mut found);
        found.extend(self.source.violations("PS3.3"));
        found
    }
}

/// The ways a rule's status, expression and reason disagree: a coded rule
/// needs a sound expression and no reason, a rule that is not checkable a
/// reason and no expression.
fn status_violations(
    status: ConditionStatus,
    expr: Option<&Expr>,
    reason: &str,
    found: &mut Vec<String>,
) {
    match (status, expr) {
        (ConditionStatus::Coded, None) => {
            found.push("a coded rule has no expression".to_owned());
        }
        (ConditionStatus::NotCheckable, Some(_)) => {
            found.push("a rule that is not checkable has an expression".to_owned());
        }
        (_, Some(expr)) => found.extend(expr.violations()),
        (_, None) => {}
    }
    match status {
        ConditionStatus::Coded if !reason.is_empty() => {
            found.push("a coded rule gives a reason".to_owned());
        }
        ConditionStatus::NotCheckable if reason.is_empty() || !is_clean_text(reason) => {
            found.push(format!(
                "the reason {reason:?} of a rule that is not checkable is empty or has stray spaces"
            ));
        }
        _ => {}
    }
}

/// The documents of the IHE-RO Technical Framework, Revision 3.0, that the
/// profile rules (`rules/ihe_ro.json`) cite, as a rule's `table` names
/// them: Volume 1 (Profiles), Volume 2 (Transactions) and Volume 3 (Content
/// Modules). `rules/README.md` pins each by its SHA-256.
pub const IHE_RO_DOCUMENTS: [&str; 3] = ["RO TF-1", "RO TF-2", "RO TF-3"];

/// The `part` of the profile rules' dataset: the IHE-RO Technical
/// Framework rather than a part of the DICOM Standard.
pub const IHE_RO_PART: &str = "IHE-RO TF";

/// An IHE-RO integration profile whose content requirements the profile
/// rules hold (requirement 13.1). Its [`Profile::id`] is how the rules file
/// writes it and how a setting stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Profile {
    /// Basic Radiation Therapy Objects Integration Profile II (RO TF-1 3).
    #[serde(rename = "BRTO-II")]
    BrtoIi,
    /// Multimodality Image Registration for Radiation Oncology (RO TF-1 4).
    #[serde(rename = "MMRO-III")]
    MmroIii,
    /// Treatment Planning – Plan Content Integration (RO TF-1 5).
    #[serde(rename = "TPPC")]
    Tppc,
}

impl Profile {
    /// Every profile, in the order of their chapters in RO TF-1.
    pub const ALL: [Profile; 3] = [Profile::BrtoIi, Profile::MmroIii, Profile::Tppc];

    /// The profile's stable id, as IHE-RO abbreviates it: `BRTO-II`,
    /// `MMRO-III` or `TPPC`.
    pub fn id(self) -> &'static str {
        match self {
            Profile::BrtoIi => "BRTO-II",
            Profile::MmroIii => "MMRO-III",
            Profile::Tppc => "TPPC",
        }
    }

    /// The profile whose [`Profile::id`] is `id`, if any.
    pub fn from_id(id: &str) -> Option<Profile> {
        Profile::ALL.into_iter().find(|p| p.id() == id)
    }

    /// The profile's title, as RO TF-1 gives it.
    pub fn title(self) -> &'static str {
        match self {
            Profile::BrtoIi => "Basic Radiation Therapy Objects Integration Profile II",
            Profile::MmroIii => "Multimodality Image Registration for Radiation Oncology",
            Profile::Tppc => "Treatment Planning – Plan Content Integration",
        }
    }
}

/// The hand-coded rule for one content requirement an IHE-RO profile places
/// on a DICOM object, cited by its section of the IHE-RO Technical
/// Framework. Kept in `rules/ihe_ro.json`.
///
/// The expression of a coded rule states what must hold, not when an
/// attribute is required: it is evaluated, as [`crate::condition::evaluate`]
/// evaluates a condition, at each item that holds or would hold the
/// attribute of `path`, and is true when the object meets the requirement
/// there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileRule {
    /// The rule's stable id: its profile's id and its number in the
    /// profile's rules, such as `TPPC:042`.
    pub id: String,
    /// The profile whose requirement this is.
    pub profile: Profile,
    /// The PS3.3 IODs the requirement applies to, by the label of their
    /// module table, such as `A.20.3-1` for RT Plan.
    pub iods: Vec<String>,
    /// The attribute the requirement is about: the tags of its sequences
    /// from the top-level data set, then its own.
    pub path: Vec<String>,
    /// The document cited, one of [`IHE_RO_DOCUMENTS`].
    pub table: String,
    /// The section of that document that states the requirement, such as
    /// `7.4.4.1.2`. The requirement as the document writes it is quoted
    /// from the Technical Framework, so it is kept in the text folder
    /// (`text/ihe_ro.json`, keyed by the rule's id), not here.
    pub section: String,
    /// The requirement in one line, in our own words, as a warning names
    /// it.
    pub summary: String,
    /// Whether the rule is coded or not checkable.
    pub status: ConditionStatus,
    /// The expression that is true when the requirement is met, when the
    /// rule is coded; `null` when it is not checkable. Always written.
    #[serde(deserialize_with = "Option::deserialize")]
    pub expr: Option<Expr>,
    /// Why the rule is not checkable. Empty when coded.
    pub reason: String,
}

impl Row for ProfileRule {
    /// The DICOM edition whose IOD labels and tags the rules use.
    fn edition(&self) -> &str {
        crate::EDITION
    }

    fn table(&self) -> &str {
        &self.table
    }

    fn key(&self) -> String {
        self.id.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        let number = self
            .id
            .strip_prefix(self.profile.id())
            .and_then(|rest| rest.strip_prefix(':'));
        if !number.is_some_and(|n| n.len() >= 3 && n.bytes().all(|b| b.is_ascii_digit())) {
            found.push(format!(
                "the id {:?} is not {}: and a number of three digits or more",
                self.id,
                self.profile.id()
            ));
        }
        if self.iods.is_empty() {
            found.push("the rule names no IOD".to_owned());
        }
        for iod in &self.iods {
            if !is_table_label(iod) {
                found.push(format!("{iod:?} is not the label of an IOD table"));
            }
        }
        if self.iods.iter().collect::<HashSet<_>>().len() != self.iods.len() {
            found.push("an IOD is named twice".to_owned());
        }
        if self.path.is_empty() {
            found.push("the rule names no attribute".to_owned());
        }
        for tag in &self.path {
            if !is_tag(tag) || !TagPattern::parse(tag).is_some_and(|t| t.is_exact()) {
                found.push(format!("{tag:?} in the path is not one tag"));
            }
        }
        if !IHE_RO_DOCUMENTS.contains(&self.table.as_str()) {
            found.push(format!("{:?} is not an IHE-RO document", self.table));
        }
        if !is_section(&self.section) {
            found.push(format!("{:?} is not a section number", self.section));
        }
        if self.summary.is_empty() || !is_clean_text(&self.summary) {
            found.push(format!(
                "the summary {:?} is empty, more than one line or has stray spaces",
                self.summary
            ));
        }
        status_violations(self.status, self.expr.as_ref(), &self.reason, &mut found);
        found
    }
}

/// Whether `text` is a section number as the IHE-RO documents write one,
/// such as `3` or `7.4.4.1.2`: numbers separated by dots.
pub fn is_section(text: &str) -> bool {
    text.split('.')
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `id` can be the key of an attribute row of the `modules` table
/// labelled `table`: `table|path…/tag`, with `#n` for a repeat.
pub fn is_attribute_key(id: &str, table: &str) -> bool {
    match id.split_once('|') {
        Some((label, path)) => {
            label == table
                && !path.is_empty()
                && path
                    .split('#')
                    .next()
                    .is_some_and(|p| p.split('/').all(is_tag))
        }
        None => false,
    }
}

/// The names of the PS3.3 IODs whose references are in the hand-curated
/// reference map (`rules/references.json`), as `iods` writes them.
pub const REFERENCE_IODS: [&str; 9] = [
    "CT Image",
    "MR Image",
    "Positron Emission Tomography Image",
    "Nuclear Medicine Image",
    "RT Structure Set",
    "RT Plan",
    "RT Dose",
    "Spatial Registration",
    "Deformable Spatial Registration",
];

/// What a reference attribute holds the UID of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceTarget {
    /// Another object's SOP Instance UID (0008,0018).
    SopInstance,
    /// A Series Instance UID (0020,000E).
    Series,
    /// A Study Instance UID (0020,000D).
    Study,
    /// A Frame of Reference UID (0020,0052).
    FrameOfReference,
}

/// One place in a scoped IOD where an attribute holds the UID of another
/// object, series, study or Frame of Reference: a row of the reference map,
/// curated by hand in `rules/references.json`. A macro row included at
/// several places is a row per place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// The label of the IOD's module table, such as `A.20.3-1`.
    pub iod: String,
    /// The IOD's name as `iods` writes it, such as `RT Plan`.
    pub iod_name: String,
    /// The label of the module's table in the IOD, such as `C.8-46`.
    pub module: String,
    /// The tags from the top-level data set to the attribute, the attribute
    /// last, through every include.
    pub path: Vec<String>,
    /// The attribute's tag, the last of `path`, such as `(0008,1155)`.
    pub tag: String,
    /// The attribute's keyword, such as `ReferencedSOPInstanceUID`.
    pub keyword: String,
    /// What the attribute holds the UID of at this place.
    pub target: ReferenceTarget,
    /// Whether PS3.6 retires the attribute.
    pub retired: bool,
    /// The `occurrence` of the attribute's `modules` row.
    pub occurrence: u32,
    /// The label of the table that defines the attribute: the module's own,
    /// or the macro's it comes from.
    pub table: String,
    /// The attribute's row in that table: PS3.3 and the `xml_id` of its
    /// `modules` row.
    pub source: Source,
}

impl Row for Reference {
    fn edition(&self) -> &str {
        &self.source.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `iod|module|path…/tag`, with `#n` for a repeat of the attribute's
    /// `modules` row, as a [`WorklistRow`] is keyed.
    fn key(&self) -> String {
        format!(
            "{}|{}|{}{}",
            self.iod,
            self.module,
            self.path.join("/"),
            occurrence_suffix(self.occurrence)
        )
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        for (what, label) in [
            ("IOD", &self.iod),
            ("module", &self.module),
            ("defining", &self.table),
        ] {
            if !is_table_label(label) {
                found.push(format!("the {what} table {label:?} is not a table label"));
            }
        }
        if self.iod_name.is_empty() || !is_clean_text(&self.iod_name) {
            found.push(format!(
                "the IOD name {:?} is empty or has stray spaces",
                self.iod_name
            ));
        }
        if self.path.is_empty() {
            found.push("the path is empty".to_owned());
        }
        for tag in &self.path {
            if !is_tag(tag) {
                found.push(format!("the path tag {tag:?} is not (gggg,eeee)"));
            }
        }
        if !is_tag(&self.tag) {
            found.push(format!("the tag {:?} is not (gggg,eeee)", self.tag));
        }
        if self.path.last() != Some(&self.tag) {
            found.push(format!("the path does not end in the tag {}", self.tag));
        }
        if !is_identifier(&self.keyword) {
            found.push(format!("the keyword {:?} is not a keyword", self.keyword));
        }
        if self.occurrence == 0 {
            found.push("the occurrence is 0".to_owned());
        }
        found.extend(self.source.violations("PS3.3"));
        found
    }
}

/// A candidate of the reference map left out of it, with the reason: one
/// attribute row of a PS3.3 module or macro table, wherever the table is
/// included. Curated by hand in `rules/reference_exclusions.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceExclusion {
    /// The key of the attribute's `modules` row, such as
    /// `10-11|(0008,1150)`.
    pub id: String,
    /// The label of the table that defines the attribute, such as `10-11`.
    pub table: String,
    /// The attribute's tag, such as `(0008,1150)`.
    pub tag: String,
    /// The attribute's keyword, such as `ReferencedSOPClassUID`.
    pub keyword: String,
    /// Why the attribute is not a reference to a SOP Instance, Series, Study
    /// or Frame of Reference.
    pub reason: String,
    /// The attribute's row in that table: PS3.3 and the `xml_id` of its
    /// `modules` row.
    pub source: Source,
}

impl Row for ReferenceExclusion {
    fn edition(&self) -> &str {
        &self.source.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// The `xml:id` the exclusion cites, so each attribute row is excluded
    /// once.
    fn key(&self) -> String {
        self.source.xml_id.clone()
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !is_attribute_key(&self.id, &self.table) {
            found.push(format!(
                "the id {:?} is not the key of a {} attribute row",
                self.id, self.table
            ));
        }
        if !is_table_label(&self.table) {
            found.push(format!("{:?} is not a table label", self.table));
        }
        if !is_tag(&self.tag) {
            found.push(format!("the tag {:?} is not (gggg,eeee)", self.tag));
        }
        let own = self.id.split('#').next().unwrap_or_default();
        if !own.ends_with(&self.tag) {
            found.push(format!(
                "the id {:?} is not of the tag {}",
                self.id, self.tag
            ));
        }
        if !is_identifier(&self.keyword) {
            found.push(format!("the keyword {:?} is not a keyword", self.keyword));
        }
        if self.reason.is_empty() || !is_clean_text(&self.reason) {
            found.push(format!(
                "the reason {:?} is empty or has stray spaces",
                self.reason
            ));
        }
        found.extend(self.source.violations("PS3.3"));
        found
    }
}

/// The parts the hand-coded rules cite, and so the parts of a
/// [`SourceText`].
pub const SOURCE_PARTS: [&str; 2] = ["PS3.3", "PS3.5"];

/// The Standard's text at one `xml:id` that hand-coded rules cite, as the
/// pinned edition prints it, with the rules that cite it. One row of the
/// `sources` dataset, which the edition diff compares to find the rules to
/// re-review. It is extracted, not written by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceText {
    /// The part cited: `PS3.3` or `PS3.5`.
    pub part: String,
    /// The `xml:id` cited.
    pub xml_id: String,
    /// The label of the table the cited paragraph is in, such as `C.8-50`.
    pub table: String,
    /// Where the text is, independent of its `xml:id`: the key of the
    /// `modules` row whose `xml_id` this is, such as
    /// `C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)`, or else
    /// `table|rule key`, such as `6.2-1|DS` or `C.12-3|ISO 2022 IR 100`.
    pub location: String,
    /// The text of each table row the cited cell is in, its cells joined
    /// with ` | `. More than one only where the cell spans rows.
    pub text: Vec<String>,
    /// Each rule that cites this `xml:id`, as `file:key`, such as
    /// `vr:DS` or `conditions:C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)`,
    /// sorted.
    pub rules: Vec<String>,
    /// The edition the text was extracted from.
    pub edition: String,
}

impl Row for SourceText {
    fn edition(&self) -> &str {
        &self.edition
    }

    fn table(&self) -> &str {
        &self.table
    }

    /// `part|xml_id`, such as `PS3.5|para_…`.
    fn key(&self) -> String {
        format!("{}|{}", self.part, self.xml_id)
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if !SOURCE_PARTS.contains(&self.part.as_str()) {
            found.push(format!("{:?} is not a part rules cite", self.part));
        }
        if !is_xml_id(&self.xml_id) {
            found.push(format!("{:?} is not an xml:id", self.xml_id));
        }
        if !is_table_label(&self.table) {
            found.push(format!("{:?} is not a table label", self.table));
        }
        let in_table = self
            .location
            .split_once('|')
            .is_some_and(|(table, rest)| table == self.table && !rest.is_empty());
        if !in_table || !is_clean_text(&self.location) {
            found.push(format!(
                "the location {:?} is not table|key in {}",
                self.location, self.table
            ));
        }
        if self.text.is_empty() {
            found.push("the source has no text".to_owned());
        }
        for text in &self.text {
            if text.is_empty() || !is_clean_text(text) {
                found.push(format!("the text {text:?} is empty or has stray spaces"));
            }
        }
        if self.rules.is_empty() {
            found.push("no rule cites the source".to_owned());
        }
        for rule in &self.rules {
            if !rule
                .split_once(':')
                .is_some_and(|(file, key)| RULE_FILES.contains(&file) && !key.is_empty())
            {
                found.push(format!("{rule:?} is not file:key of a rules file"));
            }
        }
        if !self.rules.is_sorted() {
            found.push("the rules are not sorted".to_owned());
        }
        if self.rules.windows(2).any(|w| w[0] == w[1]) {
            found.push("a rule is listed twice".to_owned());
        }
        found
    }
}

/// The names of the files in `rules/`, without `.json`, as a
/// [`SourceText`] names the rules that cite it.
pub const RULE_FILES: [&str; 5] = [
    "vr",
    "charsets",
    "conditions",
    "references",
    "reference_exclusions",
];

/// The file the edition diff writes next to the datasets.
pub const EDITION_DIFF_FILE: &str = "edition-diff.md";

/// The start of the edition diff report's first line.
const EDITION_DIFF_PREFIX: &str = "# Edition diff: ";

/// The suffix of the first line of a report with no earlier edition.
const NO_EARLIER_EDITION: &str = ", no earlier edition";

/// The first line of the edition diff report: `# Edition diff: 2026c to
/// 2027a`, or `# Edition diff: 2026c, no earlier edition` when there is no
/// `old` edition to compare with.
pub fn edition_diff_heading(old: Option<&str>, new: &str) -> String {
    match old {
        Some(old) => format!("{EDITION_DIFF_PREFIX}{old} to {new}"),
        None => format!("{EDITION_DIFF_PREFIX}{new}{NO_EARLIER_EDITION}"),
    }
}

/// The edition an edition diff report was written for, read from its first
/// line as [`edition_diff_heading`] writes it, or `None` if the line is not
/// such a heading.
pub fn edition_diff_new_edition(line: &str) -> Option<&str> {
    let rest = line.strip_prefix(EDITION_DIFF_PREFIX)?;
    let new = match rest.strip_suffix(NO_EARLIER_EDITION) {
        Some(new) => new,
        None => {
            let (old, new) = rest.split_once(" to ")?;
            if !is_edition(old) {
                return None;
            }
            new
        }
    };
    is_edition(new).then_some(new)
}

/// Whether `text` is a tag as the tables write it, `(gggg,eeee)`, in
/// upper-case hex with `x` for a repeating digit.
pub fn is_tag(text: &str) -> bool {
    TagPattern::parse(text).is_some()
        && !text.contains(|c: char| c.is_ascii_lowercase() && c != 'x')
}

/// Whether `text` is a table label as the Standard writes it, such as
/// `C.8-50`, `8.8-1a` or `A.20.3-1`: no `table_` prefix, no spaces.
pub fn is_table_label(text: &str) -> bool {
    text.contains('-')
        && text
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

/// Whether `text` is a Code String of at most 16 characters: upper-case
/// letters, digits, spaces and underscores (PS3.5 6.2). The CS rule of
/// [`crate::vr`], for a value that may not be empty.
pub fn is_code_string(text: &str) -> bool {
    crate::vr::is_code_string(text)
}

/// Whether `text` names an edition: a year and a letter, such as `2026c`.
pub fn is_edition(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 5 && bytes[..4].iter().all(u8::is_ascii_digit) && bytes[4].is_ascii_lowercase()
}

/// Whether `text` is a SHA-256 in lower-case hexadecimal.
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `text` is a keyword: a letter, then letters, digits and
/// underscores (a few UID keywords, such as `ITIS_TSN`, have one).
pub fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `text` has no leading, trailing or doubled spaces, no other
/// whitespace and no zero-width spaces (which the DocBook source puts in
/// keywords and UIDs as line-break hints).
pub fn is_clean_text(text: &str) -> bool {
    text.trim() == text
        && !text.contains("  ")
        && !text
            .chars()
            .any(|c| (c.is_whitespace() && c != ' ') || c == '\u{200B}')
}

/// Whether `text` is a UID: dot-separated numbers without leading zeros, at
/// most 64 characters (PS3.5 9.1). The UI rule of [`crate::vr`], unpadded.
pub fn is_uid(text: &str) -> bool {
    crate::vr::is_uid(text)
}

/// Whether `text` is a value multiplicity as PS3.6 writes it: `n`, `n-m`,
/// `n-n`, `n-kn`, or two of those joined by ` or `.
pub fn is_vm(text: &str) -> bool {
    text.split(" or ").all(|one| {
        let (low, high) = match one.split_once('-') {
            Some((low, high)) => (low, Some(high)),
            None => (one, None),
        };
        let is_number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        is_number(low)
            && match high {
                None => true,
                Some("n") => true,
                Some(high) => is_number(high.strip_suffix('n').unwrap_or(high)),
            }
    })
}

/// Whether `text` can be an `xml:id`: a letter or underscore, then letters,
/// digits, `_`, `-` and `.`.
pub fn is_xml_id(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A named change that should make a sound row break the schema.
    type Case<T> = (&'static str, fn(&mut T));

    fn gantry_angle() -> Element {
        Element {
            tag: "(300A,011E)".into(),
            keyword: "GantryAngle".into(),
            name: "Gantry Angle".into(),
            vr: vec!["DS".into()],
            vm: "1".into(),
            retired: false,
            note: String::new(),
            edition: "2026c".into(),
            table: "6-1".into(),
            xml_id: "para_1234".into(),
        }
    }

    fn rt_plan_storage() -> Uid {
        Uid {
            uid: "1.2.840.10008.5.1.4.1.1.481.5".into(),
            name: "RT Plan Storage".into(),
            keyword: "RTPlanStorage".into(),
            kind: UidKind::SopClass,
            uid_type: "SOP Class".into(),
            retired: false,
            edition: "2026c".into(),
            table: "A-1".into(),
            xml_id: "para_abcd".into(),
        }
    }

    fn dataset<R>(rows: Vec<R>, tables: &[&str]) -> Dataset<R> {
        Dataset {
            dataset: "test".into(),
            edition: "2026c".into(),
            part: "PS3.6".into(),
            tables: tables.iter().map(|t| t.to_string()).collect(),
            rows,
        }
    }

    #[test]
    fn a_sound_element_has_no_violations() {
        assert_eq!(gantry_angle().violations(), Vec::<String>::new());
    }

    #[test]
    fn an_element_with_a_bad_field_is_a_violation() {
        let cases: [Case<Element>; 13] = [
            ("tag", |e| e.tag = "300A,011E".into()),
            ("lower-case tag", |e| e.tag = "(300a,011e)".into()),
            ("keyword", |e| e.keyword = "Gantry Angle".into()),
            ("name", |e| e.name = "Gantry  Angle".into()),
            ("zero-width space", |e| {
                e.name = "Gantry\u{200B}Angle".into()
            }),
            ("VR", |e| e.vr = vec!["XX".into()]),
            ("VM", |e| e.vm = "one".into()),
            ("retired flag", |e| e.retired = true),
            ("note", |e| e.note = "RET (2004)".into()),
            ("no keyword", |e| e.keyword.clear()),
            ("no VR", |e| e.vr.clear()),
            ("table", |e| e.table = "A-1".into()),
            ("xml:id", |e| e.xml_id = "para 1".into()),
        ];
        for (what, change) in cases {
            let mut element = gantry_angle();
            change(&mut element);
            assert!(!element.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn retired_rows_may_lack_keyword_name_vr_and_vm() {
        let element = Element {
            tag: "(0008,0202)".into(),
            keyword: String::new(),
            name: String::new(),
            vr: vec![],
            vm: String::new(),
            retired: true,
            note: "RET (2020c)".into(),
            ..gantry_angle()
        };
        assert_eq!(element.violations(), Vec::<String>::new());
    }

    #[test]
    fn item_tags_have_no_vr() {
        let item = Element {
            tag: "(FFFE,E000)".into(),
            keyword: "Item".into(),
            name: "Item".into(),
            vr: vec![],
            ..gantry_angle()
        };
        assert_eq!(item.violations(), Vec::<String>::new());
    }

    #[test]
    fn several_vrs_and_repeating_tags_are_allowed() {
        let element = Element {
            tag: "(60xx,3000)".into(),
            keyword: "OverlayData".into(),
            name: "Overlay Data".into(),
            vr: vec!["OB".into(), "OW".into()],
            ..gantry_angle()
        };
        assert_eq!(element.violations(), Vec::<String>::new());
    }

    #[test]
    fn value_multiplicities_are_recognised() {
        for vm in ["1", "16", "1-n", "2-2n", "3-3n", "1-32", "1-n or 1"] {
            assert!(is_vm(vm), "{vm}");
        }
        for vm in ["", "n", "1-", "-n", "1-x", "1 or", "1-2n3"] {
            assert!(!is_vm(vm), "{vm}");
        }
    }

    #[test]
    fn a_sound_uid_has_no_violations() {
        assert_eq!(rt_plan_storage().violations(), Vec::<String>::new());
    }

    #[test]
    fn a_uid_with_a_bad_field_is_a_violation() {
        let cases: [Case<Uid>; 8] = [
            ("leading zero", |u| u.uid = "1.2.840.010008".into()),
            ("empty component", |u| u.uid = "1.2..3".into()),
            ("zero-width space", |u| u.uid = "1.2.\u{200B}3".into()),
            ("too long", |u| u.uid = "1.".repeat(32) + "1"),
            ("kind", |u| u.kind = UidKind::TransferSyntax),
            ("retired", |u| u.retired = true),
            ("name", |u| u.name = String::new()),
            ("table", |u| u.table = "6-1".into()),
        ];
        for (what, change) in cases {
            let mut uid = rt_plan_storage();
            change(&mut uid);
            assert!(!uid.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn the_uid_kind_follows_the_table_a_1_type() {
        assert_eq!(UidKind::from_uid_type("SOP Class"), UidKind::SopClass);
        assert_eq!(
            UidKind::from_uid_type("Transfer Syntax"),
            UidKind::TransferSyntax
        );
        assert_eq!(UidKind::from_uid_type("Meta SOP Class"), UidKind::Other);
        assert_eq!(
            UidKind::from_uid_type("Well-known SOP Instance"),
            UidKind::Other
        );
    }

    #[test]
    fn a_uid_kind_is_stored_in_snake_case() {
        assert_eq!(
            serde_json::to_string(&UidKind::TransferSyntax).unwrap(),
            "\"transfer_syntax\""
        );
        let uid = serde_json::to_value(rt_plan_storage()).unwrap();
        assert_eq!(uid["type"], "SOP Class");
        assert_eq!(uid["kind"], "sop_class");
    }

    #[test]
    fn a_row_with_an_unknown_field_does_not_load() {
        let mut row = serde_json::to_value(gantry_angle()).unwrap();
        row["extra"] = 1.into();
        assert!(serde_json::from_value::<Element>(row).is_err());
    }

    #[test]
    fn a_dataset_finds_repeated_keys_and_foreign_stamps() {
        assert!(
            dataset(vec![gantry_angle()], &ELEMENT_TABLES)
                .violations()
                .is_empty()
        );

        let repeated = dataset(vec![gantry_angle(), gantry_angle()], &ELEMENT_TABLES);
        assert_eq!(repeated.violations().len(), 1);

        let other_edition = Element {
            edition: "2025e".into(),
            ..gantry_angle()
        };
        assert_eq!(
            dataset(vec![other_edition], &ELEMENT_TABLES)
                .violations()
                .len(),
            1
        );

        assert_eq!(
            dataset(vec![gantry_angle()], &["7-1"]).violations().len(),
            1
        );
        assert_eq!(
            dataset(Vec::<Element>::new(), &["6-1"]).violations().len(),
            1
        );
    }

    #[test]
    fn a_pin_needs_an_edition_and_a_checksum_per_part() {
        let pin = Pin {
            edition: "2026c".into(),
            source: "https://dicom.nema.org/medical/dicom/2026c/source/docbook/".into(),
            parts: vec![PinnedPart {
                part: "PS3.6".into(),
                path: "part06/part06.xml".into(),
                sha256: "ab".repeat(32),
            }],
        };
        assert_eq!(pin.violations(), Vec::<String>::new());

        let mut bad = pin.clone();
        bad.parts[0].sha256 = "AB".repeat(32);
        assert_eq!(bad.violations().len(), 1);

        let mut bad = pin.clone();
        bad.edition = "current".into();
        assert!(!bad.violations().is_empty());

        let mut bad = pin.clone();
        bad.parts[0].path = "../part06.xml".into();
        assert_eq!(bad.violations().len(), 1);

        let mut bad = pin;
        bad.parts.clear();
        assert_eq!(bad.violations().len(), 1);
    }

    fn gantry_angle_row() -> ModuleAttribute {
        ModuleAttribute {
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
            xml_id: "para_1".into(),
        }
    }

    fn code_include() -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Include,
            depth: 1,
            path: vec!["(0010,2293)".into()],
            tag: String::new(),
            name: "Include Table 8.8-1 “Code Sequence Macro Attributes”".into(),
            attribute_type: String::new(),
            include: "8.8-1".into(),
            cid: "7480".into(),
            occurrence: 1,
            edition: "2026c".into(),
            table: "C.7-1".into(),
            xml_id: "para_2".into(),
        }
    }

    fn rt_beams() -> Iod {
        Iod {
            iod: "A.20.3-1".into(),
            iod_name: "RT Plan".into(),
            ie: "Plan".into(),
            module: "RT Beams".into(),
            module_table: "C.8-50".into(),
            usage: "C".into(),
            kind: IodRowKind::Module,
            edition: "2026c".into(),
            table: "A.20.3-1".into(),
            xml_id: "para_3".into(),
        }
    }

    fn pixel_measures() -> Iod {
        Iod {
            iod: "A.36-1".into(),
            iod_name: "Enhanced MR Image".into(),
            ie: String::new(),
            module: "Pixel Measures".into(),
            module_table: "C.7.6.16-2".into(),
            usage: "M".into(),
            kind: IodRowKind::FunctionalGroup,
            edition: "2026c".into(),
            table: "A.36-2".into(),
            xml_id: "para_4".into(),
        }
    }

    fn rt_plan_class() -> SopClass {
        SopClass {
            uid: "1.2.840.10008.5.1.4.1.1.481.5".into(),
            name: "RT Plan Storage".into(),
            iod: "A.20.3-1".into(),
            modality: "RTPLAN".into(),
            modality_xml_id: "para_5".into(),
            edition: "2026c".into(),
            table: "B.5-1".into(),
            xml_id: "para_6".into(),
        }
    }

    fn static_beam() -> AttributeValue {
        AttributeValue {
            path: vec!["(300A,00B0)".into(), "(300A,00C4)".into()],
            position: 0,
            value: "STATIC".into(),
            kind: ValueKind::Enumerated,
            occurrence: 1,
            edition: "2026c".into(),
            table: "C.8-50".into(),
            xml_id: "para_7".into(),
        }
    }

    #[test]
    fn sound_rows_of_the_ps3_3_and_ps3_4_datasets_have_no_violations() {
        assert_eq!(gantry_angle_row().violations(), Vec::<String>::new());
        assert_eq!(code_include().violations(), Vec::<String>::new());
        assert_eq!(rt_beams().violations(), Vec::<String>::new());
        assert_eq!(pixel_measures().violations(), Vec::<String>::new());
        assert_eq!(rt_plan_class().violations(), Vec::<String>::new());
        assert_eq!(static_beam().violations(), Vec::<String>::new());
        let no_type = ModuleAttribute {
            attribute_type: String::new(),
            ..gantry_angle_row()
        };
        assert_eq!(
            no_type.violations(),
            Vec::<String>::new(),
            "a table without Type"
        );
        let no_modality = SopClass {
            modality: String::new(),
            modality_xml_id: String::new(),
            ..rt_plan_class()
        };
        assert_eq!(no_modality.violations(), Vec::<String>::new());
    }

    #[test]
    fn module_rows_are_keyed_by_table_and_path() {
        assert_eq!(
            gantry_angle_row().key(),
            "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)"
        );
        assert_eq!(code_include().key(), "C.7-1|(0010,2293)|include:8.8-1");
        let top = ModuleAttribute {
            depth: 0,
            path: vec![],
            ..code_include()
        };
        assert_eq!(top.key(), "C.7-1|include:8.8-1");
        let again = ModuleAttribute {
            occurrence: 2,
            ..gantry_angle_row()
        };
        assert_eq!(again.key(), "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)#2");
        assert_eq!(
            gantry_angle_row().full_path(),
            ["(300A,00B0)", "(300A,0111)", "(300A,011E)"]
        );
        assert_eq!(code_include().full_path(), ["(0010,2293)"]);
        assert_eq!(rt_beams().key(), "A.20.3-1|C.8-50");
        assert_eq!(rt_plan_class().key(), "1.2.840.10008.5.1.4.1.1.481.5");
        assert_eq!(
            static_beam().key(),
            "C.8-50|(300A,00B0)/(300A,00C4)|0|STATIC"
        );
    }

    #[test]
    fn a_module_row_with_a_bad_field_is_a_violation() {
        let cases: [Case<ModuleAttribute>; 12] = [
            ("depth", |r| r.depth = 1),
            ("path tag", |r| r.path[0] = "300A,00B0".into()),
            ("tag", |r| r.tag = "(300A,011)".into()),
            ("lower-case tag", |r| r.tag = "(300a,011e)".into()),
            ("type", |r| r.attribute_type = "4".into()),
            ("include on an attribute", |r| r.include = "8.8-1".into()),
            ("name", |r| r.name = " Gantry Angle".into()),
            ("no name", |r| r.name.clear()),
            ("cid", |r| r.cid = "CID 2".into()),
            ("occurrence", |r| r.occurrence = 0),
            ("table", |r| r.table = "table_C.8-50".into()),
            ("xml:id", |r| r.xml_id = "1 2".into()),
        ];
        for (what, change) in cases {
            let mut row = gantry_angle_row();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let cases: [Case<ModuleAttribute>; 3] = [
            ("tag on an include", |r| r.tag = "(0008,0100)".into()),
            ("type on an include", |r| r.attribute_type = "1".into()),
            ("included label", |r| r.include = "table_8.8-1".into()),
        ];
        for (what, change) in cases {
            let mut row = code_include();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn an_iod_row_with_a_bad_field_is_a_violation() {
        let cases: [Case<Iod>; 8] = [
            ("iod", |r| r.iod = "A 20".into()),
            ("module table", |r| r.module_table = "sect_C.8.8.14".into()),
            ("usage", |r| r.usage = "X".into()),
            ("no IE", |r| r.ie.clear()),
            ("IE", |r| r.ie = "Plan ".into()),
            ("source table", |r| r.table = "A.20.3-2".into()),
            ("no module", |r| r.module.clear()),
            ("xml:id", |r| r.xml_id.clear()),
        ];
        for (what, change) in cases {
            let mut row = rt_beams();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let cases: [Case<Iod>; 2] = [
            ("IE on a functional group", |r| r.ie = "Image".into()),
            ("from the IOD table", |r| r.table = "A.36-1".into()),
        ];
        for (what, change) in cases {
            let mut row = pixel_measures();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_sop_class_with_a_bad_field_is_a_violation() {
        let cases: [Case<SopClass>; 7] = [
            ("uid", |r| r.uid = "1.2.840.10008.5.1.4.1.1.481.05".into()),
            ("name", |r| r.name.clear()),
            ("iod", |r| r.iod = "sect_A.20".into()),
            ("modality", |r| r.modality = "rtplan".into()),
            ("modality without source", |r| r.modality_xml_id.clear()),
            ("source without modality", |r| r.modality.clear()),
            ("table", |r| r.table = "A-1".into()),
        ];
        for (what, change) in cases {
            let mut row = rt_plan_class();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_value_with_a_bad_field_is_a_violation() {
        let cases: [Case<AttributeValue>; 6] = [
            ("no path", |r| r.path.clear()),
            ("path tag", |r| r.path[1] = "(300A,00C4".into()),
            ("no value", |r| r.value.clear()),
            ("value", |r| r.value = "STATIC ".into()),
            ("occurrence", |r| r.occurrence = 0),
            ("table", |r| r.table = "C 8-50".into()),
        ];
        for (what, change) in cases {
            let mut row = static_beam();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn new_rows_with_an_unknown_or_missing_field_do_not_load() {
        fn refused<T: serde::de::DeserializeOwned + Serialize>(row: &T) {
            let mut extra = serde_json::to_value(row).unwrap();
            extra["extra"] = 1.into();
            assert!(serde_json::from_value::<T>(extra).is_err());
            let mut missing = serde_json::to_value(row).unwrap();
            missing.as_object_mut().unwrap().remove("xml_id");
            assert!(serde_json::from_value::<T>(missing).is_err());
        }
        refused(&gantry_angle_row());
        refused(&rt_beams());
        refused(&rt_plan_class());
        refused(&static_beam());
        refused(&patients_name());
        let mut unknown_kind = serde_json::to_value(static_beam()).unwrap();
        unknown_kind["kind"] = "suggested".into();
        assert!(serde_json::from_value::<AttributeValue>(unknown_kind).is_err());
    }

    #[test]
    fn kinds_and_types_are_stored_as_the_files_write_them() {
        let row = serde_json::to_value(gantry_angle_row()).unwrap();
        assert_eq!(row["kind"], "attribute");
        assert_eq!(row["type"], "1C");
        assert_eq!(
            serde_json::to_value(pixel_measures()).unwrap()["kind"],
            "functional_group"
        );
        assert_eq!(
            serde_json::to_value(static_beam()).unwrap()["kind"],
            "enumerated"
        );
    }

    #[test]
    fn a_modules_dataset_finds_repeated_keys() {
        let rows = vec![gantry_angle_row(), code_include()];
        assert!(dataset(rows, &["C.8-50", "C.7-1"]).violations().is_empty());
        let repeated = dataset(vec![gantry_angle_row(), gantry_angle_row()], &["C.8-50"]);
        assert_eq!(repeated.violations().len(), 1);
        let numbered = ModuleAttribute {
            occurrence: 2,
            ..gantry_angle_row()
        };
        assert!(
            dataset(vec![gantry_angle_row(), numbered], &["C.8-50"])
                .violations()
                .is_empty()
        );
    }

    #[test]
    fn tags_labels_and_code_strings_are_recognised() {
        for tag in ["(300A,011E)", "(60xx,3000)", "(0028,04x2)"] {
            assert!(is_tag(tag), "{tag}");
        }
        for tag in ["(300a,011e)", "300A,011E", "(300A,011E", "(60XX,3000)x", ""] {
            assert!(!is_tag(tag), "{tag}");
        }
        for label in ["C.8-50", "8.8-1a", "10-11", "A.20.3-1", "C.7.6.16-2"] {
            assert!(is_table_label(label), "{label}");
        }
        for label in ["", "table_C.8-50", "C.8.8.14", " C.8-50", "C 8-50", "-1"] {
            assert!(!is_table_label(label), "{label}");
        }
        for cs in ["RTPLAN", "MR", "WHOLE BODY", "OT_2"] {
            assert!(is_code_string(cs), "{cs}");
        }
        for cs in ["", "rtplan", "RT-PLAN", "SEVENTEEN_LETTERS"] {
            assert!(!is_code_string(cs), "{cs}");
        }
    }

    fn patients_name() -> DeidRow {
        DeidRow {
            name: "Patient's Name".into(),
            tag: "(0010,0010)".into(),
            retired: "N".into(),
            in_std_comp_iod: "Y".into(),
            basic: "Z".into(),
            retain_safe_private: String::new(),
            retain_uids: String::new(),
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
            xml_id: "para_8".into(),
        }
    }

    #[test]
    fn a_sound_deid_row_has_no_violations() {
        assert_eq!(patients_name().violations(), Vec::<String>::new());
        let compound = DeidRow {
            tag: "(0018,1000)".into(),
            basic: "X/Z/D".into(),
            retain_device_identity: "K".into(),
            ..patients_name()
        };
        assert_eq!(compound.violations(), Vec::<String>::new());
        let repeating = DeidRow {
            tag: "(50xx,xxxx)".into(),
            retired: "Y".into(),
            in_std_comp_iod: "N".into(),
            basic: "X".into(),
            clean_graphics: "C".into(),
            ..patients_name()
        };
        assert_eq!(repeating.violations(), Vec::<String>::new());
        let private = DeidRow {
            tag: DEID_PRIVATE_TAG.into(),
            basic: "X".into(),
            retain_safe_private: "C".into(),
            ..patients_name()
        };
        assert_eq!(private.violations(), Vec::<String>::new());
        assert_eq!(private.tag_pattern(), None);
        for code in DEID_ACTIONS {
            let row = DeidRow {
                basic: code.into(),
                clean_descriptors: code.into(),
                ..patients_name()
            };
            assert_eq!(row.violations(), Vec::<String>::new(), "{code}");
        }
    }

    #[test]
    fn a_deid_row_with_a_bad_field_is_a_violation() {
        let cases: [Case<DeidRow>; 13] = [
            ("tag", |r| r.tag = "0010,0010".into()),
            ("lower-case tag", |r| r.tag = "(60XX,3000)x".into()),
            ("lower-case hex", |r| r.tag = "(0020,000d)".into()),
            ("no name", |r| r.name.clear()),
            ("name", |r| r.name = "Patient's  Name".into()),
            ("no basic code", |r| r.basic.clear()),
            ("basic code", |r| r.basic = "Q".into()),
            ("option code", |r| r.retain_uids = "KK".into()),
            ("last option code", |r| r.clean_graphics = "z".into()),
            ("retired", |r| r.retired = "R".into()),
            ("in std. comp. IOD", |r| r.in_std_comp_iod = "Maybe".into()),
            ("table", |r| r.table = "A-1".into()),
            ("xml:id", |r| r.xml_id = "para 8".into()),
        ];
        for (what, change) in cases {
            let mut row = patients_name();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_deid_dataset_finds_a_tag_listed_twice() {
        assert!(
            dataset(vec![patients_name()], &[DEID_TABLE])
                .violations()
                .is_empty()
        );
        let twice = dataset(vec![patients_name(), patients_name()], &[DEID_TABLE]);
        assert_eq!(twice.violations().len(), 1);
    }

    #[test]
    fn each_option_column_has_its_header_and_field() {
        assert_eq!(DeidOption::ALL.len(), 10);
        assert_eq!(DeidOption::ALL[1].header(), "Rtn. UIDs Opt.");
        let headers: HashSet<&str> = DeidOption::ALL.iter().map(|o| o.header()).collect();
        assert_eq!(headers.len(), 10);

        // Each option reads its own field, and a blank cell stays blank.
        let mut row = patients_name();
        let fields: [&mut String; 10] = [
            &mut row.retain_safe_private,
            &mut row.retain_uids,
            &mut row.retain_device_identity,
            &mut row.retain_institution_identity,
            &mut row.retain_patient_characteristics,
            &mut row.retain_longitudinal_full_dates,
            &mut row.retain_longitudinal_modified_dates,
            &mut row.clean_descriptors,
            &mut row.clean_structured_content,
            &mut row.clean_graphics,
        ];
        for (index, field) in fields.into_iter().enumerate() {
            *field = format!("code {index}");
        }
        for (index, option) in DeidOption::ALL.into_iter().enumerate() {
            assert_eq!(row.option(option), format!("code {index}"), "{option:?}");
            assert_eq!(patients_name().option(option), "", "{option:?}");
        }
    }

    #[test]
    fn deid_options_and_fields_are_named_alike_in_snake_case() {
        let row = serde_json::to_value(patients_name()).unwrap();
        for option in DeidOption::ALL {
            let name = serde_json::to_value(option).unwrap();
            let name = name.as_str().unwrap();
            assert!(row.get(name).is_some(), "{name}");
        }
        assert_eq!(
            serde_json::to_string(&DeidOption::RetainLongitudinalFullDates).unwrap(),
            "\"retain_longitudinal_full_dates\""
        );
    }

    fn source(part: &str) -> Source {
        Source {
            edition: "2026c".into(),
            part: part.into(),
            xml_id: "para_9".into(),
        }
    }

    fn ds_rule() -> VrRule {
        VrRule {
            vr: "DS".into(),
            name: "Decimal String".into(),
            max_length: Some(16),
            length_unit: LengthUnit::Bytes,
            repertoire: Repertoire::DecimalString,
            format: Format::DecimalString,
            unit_size: None,
            multi_valued: true,
            padding: Padding::Space,
            table: "6.2-1".into(),
            source: source("PS3.5"),
        }
    }

    fn us_rule() -> VrRule {
        VrRule {
            vr: "US".into(),
            name: "Unsigned Short".into(),
            max_length: None,
            repertoire: Repertoire::NotApplicable,
            format: Format::Unsigned(16),
            unit_size: Some(2),
            padding: Padding::None,
            ..ds_rule()
        }
    }

    fn latin_1() -> CharacterSetTerm {
        CharacterSetTerm {
            term: "ISO 2022 IR 100".into(),
            description: "Latin alphabet No. 1".into(),
            code_extensions: true,
            designations: vec![
                Designation {
                    element: Some(CodeElement::G1),
                    iso_registration: "ISO-IR 100".into(),
                    escape_sequence: "ESC 02/13 04/01".into(),
                    codec: Codec::Iso8859_1,
                },
                Designation {
                    element: Some(CodeElement::G0),
                    iso_registration: "ISO-IR 6".into(),
                    escape_sequence: "ESC 02/08 04/02".into(),
                    codec: Codec::Ascii,
                },
            ],
            table: "C.12-3".into(),
            source: source("PS3.3"),
        }
    }

    fn utf_8() -> CharacterSetTerm {
        CharacterSetTerm {
            term: "ISO_IR 192".into(),
            description: "Unicode in UTF-8".into(),
            code_extensions: false,
            designations: vec![Designation {
                element: None,
                iso_registration: String::new(),
                escape_sequence: String::new(),
                codec: Codec::Utf8,
            }],
            table: "C.12-5".into(),
            source: source("PS3.3"),
        }
    }

    #[test]
    fn sound_rules_have_no_violations() {
        assert_eq!(source("PS3.5").violations("PS3.5"), Vec::<String>::new());
        assert_eq!(ds_rule().violations(), Vec::<String>::new());
        assert_eq!(us_rule().violations(), Vec::<String>::new());
        assert_eq!(latin_1().violations(), Vec::<String>::new());
        assert_eq!(utf_8().violations(), Vec::<String>::new());
        let default = CharacterSetTerm {
            term: String::new(),
            description: "Default repertoire".into(),
            code_extensions: false,
            designations: vec![Designation {
                escape_sequence: String::new(),
                ..latin_1().designations[1].clone()
            }],
            table: "C.12-2".into(),
            ..latin_1()
        };
        assert_eq!(default.violations(), Vec::<String>::new());
        assert_eq!(default.key(), DEFAULT_TERM_KEY);
        assert_eq!(latin_1().key(), "ISO 2022 IR 100");
        assert_eq!(ds_rule().key(), "DS");
    }

    #[test]
    fn a_source_must_cite_its_part_and_an_xml_id_of_an_edition() {
        let cases: [Case<Source>; 3] = [
            ("edition", |s| s.edition = "current".into()),
            ("part", |s| s.part = "PS3.3".into()),
            ("xml:id", |s| s.xml_id = "para 9".into()),
        ];
        for (what, change) in cases {
            let mut cited = source("PS3.5");
            change(&mut cited);
            assert!(!cited.violations("PS3.5").is_empty(), "{what}");
        }
    }

    #[test]
    fn a_vr_rule_with_a_bad_field_is_a_violation() {
        let cases: [Case<VrRule>; 8] = [
            ("unknown VR", |r| r.vr = "XX".into()),
            ("name", |r| r.name = " Decimal String".into()),
            ("wrong part", |r| r.source.part = "PS3.6".into()),
            ("bad xml:id", |r| r.source.xml_id = "1 2".into()),
            ("wrong table", |r| r.table = "6.2-2".into()),
            ("unit on a text VR", |r| r.unit_size = Some(1)),
            ("no repertoire on a text VR", |r| {
                r.repertoire = Repertoire::NotApplicable
            }),
            ("characters without a maximum", |r| {
                r.length_unit = LengthUnit::Characters;
                r.max_length = None;
            }),
        ];
        for (what, change) in cases {
            let mut rule = ds_rule();
            change(&mut rule);
            assert!(!rule.violations().is_empty(), "{what}");
        }
        let cases: [Case<VrRule>; 3] = [
            ("no unit on a binary VR", |r| r.unit_size = None),
            ("zero unit", |r| r.unit_size = Some(0)),
            ("padding on a binary VR", |r| r.padding = Padding::Space),
        ];
        for (what, change) in cases {
            let mut rule = us_rule();
            change(&mut rule);
            assert!(!rule.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_character_set_term_with_a_bad_field_is_a_violation() {
        let cases: [Case<CharacterSetTerm>; 10] = [
            ("term", |t| t.term = "ISO 2022  IR 100".into()),
            ("description", |t| t.description.clear()),
            ("code extensions", |t| t.code_extensions = false),
            ("no designations", |t| t.designations.clear()),
            ("no escape", |t| t.designations[0].escape_sequence.clear()),
            ("bad escape", |t| {
                t.designations[0].escape_sequence = "ESC 2/13 4/1".into()
            }),
            ("registration", |t| {
                t.designations[0].iso_registration = "IR 100".into()
            }),
            ("no code element", |t| t.designations[0].element = None),
            ("table", |t| t.table = "C.12-1".into()),
            ("wrong part", |t| t.source.part = "PS3.5".into()),
        ];
        for (what, change) in cases {
            let mut term = latin_1();
            change(&mut term);
            assert!(!term.violations().is_empty(), "{what}");
        }
        let cases: [Case<CharacterSetTerm>; 3] = [
            ("code element", |t| {
                t.designations[0].element = Some(CodeElement::G0)
            }),
            ("codec", |t| t.designations[0].codec = Codec::Iso8859_1),
            ("default outside C.12-2", |t| t.term.clear()),
        ];
        for (what, change) in cases {
            let mut term = utf_8();
            change(&mut term);
            assert!(!term.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn escape_sequences_are_read_as_the_standard_writes_them() {
        let escape = |text: &str| {
            Designation {
                escape_sequence: text.into(),
                ..latin_1().designations[0].clone()
            }
            .escape_bytes()
        };
        assert_eq!(escape("ESC 02/13 04/01"), Some(vec![0x1B, 0x2D, 0x41]));
        assert_eq!(
            escape("ESC 02/04 02/08 04/04"),
            Some(vec![0x1B, 0x24, 0x28, 0x44])
        );
        for bad in [
            "",
            "ESC",
            "02/13 04/01",
            "ESC 2D 41",
            "ESC 08/00",
            "ESC 02/16",
        ] {
            assert_eq!(escape(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn rules_with_an_unknown_field_or_value_do_not_load() {
        let mut extra = serde_json::to_value(ds_rule()).unwrap();
        extra["extra"] = 1.into();
        assert!(serde_json::from_value::<VrRule>(extra).is_err());
        let mut format = serde_json::to_value(ds_rule()).unwrap();
        format["format"] = "roman_numeral".into();
        assert!(serde_json::from_value::<VrRule>(format).is_err());
        let mut source = serde_json::to_value(ds_rule()).unwrap();
        source["source"]["page"] = 3.into();
        assert!(serde_json::from_value::<VrRule>(source).is_err());
        let mut codec = serde_json::to_value(latin_1()).unwrap();
        codec["designations"][0]["codec"] = "iso_8859_16".into();
        assert!(serde_json::from_value::<CharacterSetTerm>(codec).is_err());
        let mut missing = serde_json::to_value(latin_1()).unwrap();
        missing.as_object_mut().unwrap().remove("source");
        assert!(serde_json::from_value::<CharacterSetTerm>(missing).is_err());
    }

    #[test]
    fn rules_are_stored_as_the_files_write_them() {
        let rule = serde_json::to_value(us_rule()).unwrap();
        assert_eq!(rule["format"], serde_json::json!({"unsigned": 16}));
        assert_eq!(rule["repertoire"], "not_applicable");
        assert_eq!(rule["padding"], "none");
        assert_eq!(
            serde_json::to_value(ds_rule()).unwrap()["length_unit"],
            "bytes"
        );
        let term = serde_json::to_value(latin_1()).unwrap();
        assert_eq!(term["designations"][0]["element"], "G1");
        assert_eq!(term["designations"][0]["codec"], "iso_8859_1");
        assert_eq!(
            serde_json::to_value(utf_8()).unwrap()["designations"][0]["element"],
            serde_json::Value::Null
        );
        assert_eq!(
            serde_json::to_value(Codec::JisX0201Katakana).unwrap(),
            "jis_x0201_katakana"
        );
        assert_eq!(serde_json::to_value(Codec::Gb18030).unwrap(), "gb18030");
    }

    fn gantry_description() -> Description {
        Description {
            path: vec![
                "(300A,00B0)".into(),
                "(300A,0111)".into(),
                "(300A,011E)".into(),
            ],
            occurrence: 1,
            paragraphs: vec![
                "Gantry angle of radiation source.".into(),
                "- See Section C.8.8.25.6.1.".into(),
            ],
            edition: "2026c".into(),
            table: "C.8-50".into(),
            xml_id: "para_8".into(),
        }
    }

    fn code(cid: &str, scheme: &str, value: &str) -> ContextGroupCode {
        ContextGroupCode {
            kind: ContextGroupRowKind::Code,
            cid: cid.into(),
            group: "General External Radiotherapy Procedure Technique".into(),
            extensible: Some(true),
            scheme: scheme.into(),
            value: value.into(),
            meaning: "Fixed Beam".into(),
            include: String::new(),
            occurrence: 1,
            edition: "2026c".into(),
            table: format!("CID {cid}"),
            xml_id: "para_9".into(),
        }
    }

    fn include_of(cid: &str, included: &str) -> ContextGroupCode {
        ContextGroupCode {
            kind: ContextGroupRowKind::Include,
            scheme: String::new(),
            value: String::new(),
            meaning: String::new(),
            include: included.into(),
            ..code(cid, "", "")
        }
    }

    fn unlisted(cid: &str) -> ContextGroupCode {
        ContextGroupCode {
            kind: ContextGroupRowKind::Unlisted,
            extensible: None,
            xml_id: format!("sect_CID_{cid}"),
            ..include_of(cid, "")
        }
    }

    #[test]
    fn sound_descriptions_and_context_group_rows_have_no_violations() {
        assert_eq!(gantry_description().violations(), Vec::<String>::new());
        let empty = Description {
            paragraphs: Vec::new(),
            ..gantry_description()
        };
        assert_eq!(
            empty.violations(),
            Vec::<String>::new(),
            "a cell may be empty"
        );
        assert_eq!(
            code("9511", "DCM", "130102").violations(),
            Vec::<String>::new()
        );
        assert_eq!(
            include_of("9583", "9511").violations(),
            Vec::<String>::new()
        );
        assert_eq!(unlisted("82").violations(), Vec::<String>::new());
        for stated in [Some(true), Some(false)] {
            let row = ContextGroupCode {
                extensible: stated,
                ..unlisted("5002")
            };
            assert_eq!(row.violations(), Vec::<String>::new(), "{stated:?}");
        }
        let non_extensible = ContextGroupCode {
            extensible: Some(false),
            ..code("9511", "DCM", "130102")
        };
        assert_eq!(non_extensible.violations(), Vec::<String>::new());
    }

    #[test]
    fn a_description_is_keyed_as_its_modules_row() {
        assert_eq!(gantry_description().key(), gantry_angle_row().key());
        let again = Description {
            occurrence: 2,
            ..gantry_description()
        };
        let row = ModuleAttribute {
            occurrence: 2,
            ..gantry_angle_row()
        };
        assert_eq!(again.key(), row.key());
        assert_eq!(again.key(), "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)#2");
    }

    #[test]
    fn a_description_with_a_bad_field_is_a_violation() {
        let cases: [Case<Description>; 7] = [
            ("no path", |r| r.path.clear()),
            ("path tag", |r| r.path[0] = "300A,00B0".into()),
            ("occurrence", |r| r.occurrence = 0),
            ("empty paragraph", |r| r.paragraphs.push(String::new())),
            ("unclean paragraph", |r| {
                r.paragraphs[0] = "Gantry\nangle".into()
            }),
            ("table", |r| r.table = "table_C.8-50".into()),
            ("xml:id", |r| r.xml_id = "1".into()),
        ];
        for (what, change) in cases {
            let mut row = gantry_description();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn context_group_rows_are_keyed_by_cid_and_code() {
        assert_eq!(code("9511", "DCM", "130102").key(), "9511|DCM|130102");
        let again = ContextGroupCode {
            occurrence: 2,
            ..code("4", "SCT", "46862004")
        };
        assert_eq!(again.key(), "4|SCT|46862004#2");
        assert_eq!(include_of("9583", "9511").key(), "9583|include:9511");
        assert_eq!(unlisted("82").key(), "82|unlisted");
    }

    #[test]
    fn a_context_group_row_with_a_bad_field_is_a_violation() {
        let cases: [Case<ContextGroupCode>; 11] = [
            ("no Type on a code", |r| r.extensible = None),
            ("cid", |r| r.cid = "CID 9511".into()),
            ("no cid", |r| r.cid.clear()),
            ("group", |r| r.group = " General".into()),
            ("no scheme", |r| r.scheme.clear()),
            ("value", |r| r.value = "130102 ".into()),
            ("no meaning", |r| r.meaning.clear()),
            ("include on a code", |r| r.include = "9512".into()),
            ("occurrence", |r| r.occurrence = 0),
            ("table", |r| r.table = "table_CID_9511".into()),
            ("xml:id", |r| r.xml_id = "para 9".into()),
        ];
        for (what, change) in cases {
            let mut row = code("9511", "DCM", "130102");
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let cases: [Case<ContextGroupCode>; 5] = [
            ("no Type on an include", |r| r.extensible = None),
            ("value on an include", |r| r.value = "130102".into()),
            ("included cid", |r| r.include = "CID 9511".into()),
            ("no included cid", |r| r.include.clear()),
            ("repeated include", |r| r.occurrence = 2),
        ];
        for (what, change) in cases {
            let mut row = include_of("9583", "9511");
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let cases: [Case<ContextGroupCode>; 2] = [
            ("meaning on an unlisted group", |r| {
                r.meaning = "UCUM".into()
            }),
            ("include on an unlisted group", |r| r.include = "83".into()),
        ];
        for (what, change) in cases {
            let mut row = unlisted("82");
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_context_groups_dataset_refuses_a_code_listed_twice() {
        let rows = vec![
            include_of("9583", "9511"),
            code("9511", "DCM", "130102"),
            code("9511", "DCM", "130103"),
        ];
        assert!(
            dataset(rows, &["CID 9583", "CID 9511"])
                .violations()
                .is_empty()
        );
        let twice = vec![code("9511", "DCM", "130102"), code("9511", "DCM", "130102")];
        assert_eq!(dataset(twice, &["CID 9511"]).violations().len(), 1);
        let numbered = ContextGroupCode {
            occurrence: 2,
            ..code("9511", "DCM", "130102")
        };
        let rows = vec![code("9511", "DCM", "130102"), numbered];
        assert!(dataset(rows, &["CID 9511"]).violations().is_empty());
    }

    #[test]
    fn descriptions_and_context_group_rows_load_only_with_their_fields() {
        fn refused<T: serde::de::DeserializeOwned + Serialize>(row: &T) {
            let mut extra = serde_json::to_value(row).unwrap();
            extra["extra"] = 1.into();
            assert!(serde_json::from_value::<T>(extra).is_err());
            let mut missing = serde_json::to_value(row).unwrap();
            missing.as_object_mut().unwrap().remove("xml_id");
            assert!(serde_json::from_value::<T>(missing).is_err());
        }
        refused(&gantry_description());
        refused(&code("9511", "DCM", "130102"));
        assert_eq!(
            serde_json::to_value(include_of("9583", "9511")).unwrap()["kind"],
            "include"
        );
        // A Type the group does not give is left out, and reads back as
        // not given; a stated one is kept, false included.
        let unstated = serde_json::to_value(unlisted("82")).unwrap();
        assert!(unstated.get("extensible").is_none());
        assert_eq!(
            serde_json::from_value::<ContextGroupCode>(unstated)
                .unwrap()
                .extensible,
            None
        );
        let stated = ContextGroupCode {
            extensible: Some(false),
            ..code("9511", "DCM", "130102")
        };
        assert_eq!(
            serde_json::to_value(&stated).unwrap()["extensible"],
            serde_json::Value::Bool(false)
        );
        assert_eq!(
            serde_json::to_value(unlisted("82")).unwrap()["kind"],
            "unlisted"
        );
        let mut kind = serde_json::to_value(code("9511", "DCM", "130102")).unwrap();
        kind["kind"] = "template".into();
        assert!(serde_json::from_value::<ContextGroupCode>(kind).is_err());
    }

    fn gantry_worklist_row() -> WorklistRow {
        WorklistRow {
            iod: "A.20.3-1".into(),
            iod_name: "RT Plan".into(),
            module: "C.8-50".into(),
            kind: IodRowKind::Module,
            path: vec![
                "(300A,00B0)".into(),
                "(300A,0111)".into(),
                "(300A,011E)".into(),
            ],
            attribute_type: "1C".into(),
            occurrence: 1,
            edition: "2026c".into(),
            table: "C.8-50".into(),
            xml_id: "para_1".into(),
        }
    }

    fn tag_path(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    fn equals(path: &str, value: &str) -> Expr {
        Expr::Equals {
            path: tag_path(path),
            value: value.into(),
            position: 0,
        }
    }

    /// The Approval Module's Review Date rule.
    fn review_date() -> ConditionRule {
        ConditionRule {
            id: "C.8-52|(300E,0004)".into(),
            table: "C.8-52".into(),
            source: source("PS3.3"),
            status: ConditionStatus::Coded,
            expr: Some(Expr::Or {
                exprs: vec![
                    equals("(300E,0002)", "APPROVED"),
                    equals("(300E,0002)", "REJECTED"),
                ],
            }),
            reason: String::new(),
        }
    }

    fn not_checkable() -> ConditionRule {
        ConditionRule {
            id: "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)".into(),
            table: "C.8-50".into(),
            status: ConditionStatus::NotCheckable,
            expr: None,
            reason: "Whether the value changes during the Beam compares Items.".into(),
            ..review_date()
        }
    }

    #[test]
    fn sound_worklist_rows_and_condition_rules_have_no_violations() {
        assert_eq!(gantry_worklist_row().violations(), Vec::<String>::new());
        assert_eq!(review_date().violations(), Vec::<String>::new());
        assert_eq!(not_checkable().violations(), Vec::<String>::new());
        let every_operation = ConditionRule {
            expr: Some(Expr::And {
                exprs: vec![
                    Expr::Present {
                        path: tag_path(".. .. (300A,00D0)"),
                    },
                    Expr::ValueCount {
                        path: tag_path("/ (300A,0070)"),
                        compare: Compare::AtLeast,
                        count: 1,
                    },
                    Expr::Not {
                        expr: Box::new(Expr::AnyItem {
                            path: tag_path("(3010,002E)"),
                            expr: Box::new(equals("(0008,0100)", "130333")),
                        }),
                    },
                ],
            }),
            ..review_date()
        };
        assert_eq!(every_operation.violations(), Vec::<String>::new());
    }

    #[test]
    fn worklist_rows_and_rules_are_keyed_as_the_schema_says() {
        assert_eq!(
            gantry_worklist_row().key(),
            "A.20.3-1|C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)"
        );
        let again = WorklistRow {
            occurrence: 2,
            ..gantry_worklist_row()
        };
        assert_eq!(
            again.key(),
            "A.20.3-1|C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)#2"
        );
        assert_eq!(review_date().key(), "para_9", "the cited xml:id");
        assert_eq!(review_date().edition(), "2026c");
    }

    #[test]
    fn a_worklist_row_with_a_bad_field_is_a_violation() {
        let cases: [Case<WorklistRow>; 9] = [
            ("iod", |r| r.iod = "A 20".into()),
            ("module", |r| r.module = "sect_C.8.8.14".into()),
            ("table", |r| r.table = "table_C.8-50".into()),
            ("iod name", |r| r.iod_name = " RT Plan".into()),
            ("no path", |r| r.path.clear()),
            ("path tag", |r| r.path[0] = "300A,00B0".into()),
            ("type", |r| r.attribute_type = "1".into()),
            ("occurrence", |r| r.occurrence = 0),
            ("xml:id", |r| r.xml_id = "para 1".into()),
        ];
        for (what, change) in cases {
            let mut row = gantry_worklist_row();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_condition_rule_with_a_bad_field_is_a_violation() {
        let cases: [Case<ConditionRule>; 15] = [
            ("coded without an expression", |r| r.expr = None),
            ("coded with a reason", |r| r.reason = "Because.".into()),
            ("not checkable with an expression", |r| {
                r.status = ConditionStatus::NotCheckable;
                r.reason = "Because.".into();
            }),
            ("a path of two tags", |r| {
                r.expr = Some(Expr::Present {
                    path: tag_path("(300A,00B0) (300A,00B2)"),
                })
            }),
            ("a root that is not first", |r| {
                r.expr = Some(Expr::Present {
                    path: tag_path(".. / (300A,00B2)"),
                })
            }),
            ("two roots", |r| {
                r.expr = Some(Expr::Present {
                    path: tag_path("/ / (300A,00B2)"),
                })
            }),
            ("no tag", |r| {
                r.expr = Some(Expr::Present {
                    path: tag_path(".."),
                })
            }),
            ("a repeating tag", |r| {
                r.expr = Some(Expr::Present {
                    path: tag_path("(60xx,3000)"),
                })
            }),
            ("an and of one", |r| {
                r.expr = Some(Expr::And {
                    exprs: vec![equals("(300E,0002)", "APPROVED")],
                })
            }),
            ("a bad path inside", |r| {
                r.expr = Some(Expr::Not {
                    expr: Box::new(Expr::AnyItem {
                        path: tag_path("(3010,002E)"),
                        expr: Box::new(equals("3010,002E", "1")),
                    }),
                })
            }),
            ("an empty value", |r| {
                r.expr = Some(equals("(300E,0002)", ""))
            }),
            ("an id of another table", |r| {
                r.id = "C.8-51|(300E,0004)".into()
            }),
            ("an id without a path", |r| r.id = "C.8-52|".into()),
            ("wrong part", |r| r.source.part = "PS3.5".into()),
            ("table", |r| r.table = "C 8-52".into()),
        ];
        for (what, change) in cases {
            let mut rule = review_date();
            change(&mut rule);
            assert!(!rule.violations().is_empty(), "{what}");
        }
        let cases: [Case<ConditionRule>; 2] = [
            ("not checkable without a reason", |r| r.reason.clear()),
            ("coded without an expression", |r| {
                r.status = ConditionStatus::Coded;
                r.reason.clear();
            }),
        ];
        for (what, change) in cases {
            let mut rule = not_checkable();
            change(&mut rule);
            assert!(!rule.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_conditions_dataset_has_one_rule_per_xml_id() {
        assert!(
            dataset(vec![review_date()], &["C.8-52"])
                .violations()
                .is_empty()
        );
        let twice = dataset(vec![review_date(), not_checkable()], &["C.8-52", "C.8-50"]);
        assert_eq!(twice.violations().len(), 1, "both cite para_9");
    }

    #[test]
    fn a_condition_rule_with_an_unknown_or_missing_field_does_not_load() {
        let sound = serde_json::to_value(review_date()).unwrap();
        assert_eq!(
            serde_json::from_value::<ConditionRule>(sound.clone()).unwrap(),
            review_date()
        );
        let mut extra = sound.clone();
        extra["reviewed"] = true.into();
        assert!(serde_json::from_value::<ConditionRule>(extra).is_err());
        for field in ["id", "table", "source", "status", "expr", "reason"] {
            let mut missing = sound.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<ConditionRule>(missing).is_err(),
                "without {field}"
            );
        }
        let mut node = sound.clone();
        node["expr"]["exprs"][0]["tag"] = "(300E,0002)".into();
        assert!(
            serde_json::from_value::<ConditionRule>(node).is_err(),
            "an unknown field in an expression"
        );
        let mut position = sound.clone();
        position["expr"]["exprs"][0]
            .as_object_mut()
            .unwrap()
            .remove("position");
        assert!(
            serde_json::from_value::<ConditionRule>(position).is_err(),
            "a missing field in an expression"
        );
        let mut op = sound.clone();
        op["expr"]["op"] = "xor".into();
        assert!(serde_json::from_value::<ConditionRule>(op).is_err(), "op");
        let mut status = sound.clone();
        status["status"] = "draft".into();
        assert!(
            serde_json::from_value::<ConditionRule>(status).is_err(),
            "status"
        );
        let mut compare = sound;
        compare["expr"] = serde_json::json!({
            "op": "value_count", "path": ["(300A,0080)"], "compare": "more_than", "count": 0
        });
        assert!(
            serde_json::from_value::<ConditionRule>(compare).is_err(),
            "compare"
        );
        let mut negative = serde_json::to_value(review_date()).unwrap();
        negative["expr"] = serde_json::json!({
            "op": "value_count", "path": ["(300A,0080)"], "compare": "at_least", "count": -1
        });
        assert!(
            serde_json::from_value::<ConditionRule>(negative).is_err(),
            "a negative count"
        );

        let mut row = serde_json::to_value(gantry_worklist_row()).unwrap();
        row["extra"] = 1.into();
        assert!(serde_json::from_value::<WorklistRow>(row).is_err());
        let mut row = serde_json::to_value(gantry_worklist_row()).unwrap();
        row.as_object_mut().unwrap().remove("xml_id");
        assert!(serde_json::from_value::<WorklistRow>(row).is_err());
        let mut row = serde_json::to_value(gantry_worklist_row()).unwrap();
        row["condition"] = serde_json::json!(["Quoted text."]);
        assert!(
            serde_json::from_value::<WorklistRow>(row).is_err(),
            "the condition text is kept in the text folder"
        );
    }

    #[test]
    fn condition_rules_are_stored_as_the_file_writes_them() {
        let rule = serde_json::to_value(review_date()).unwrap();
        assert_eq!(rule["status"], "coded");
        assert_eq!(rule["expr"]["op"], "or");
        assert_eq!(
            rule["expr"]["exprs"][0],
            serde_json::json!({
                "op": "equals", "path": ["(300E,0002)"], "value": "APPROVED", "position": 0
            })
        );
        let rule = serde_json::to_value(not_checkable()).unwrap();
        assert_eq!(rule["status"], "not_checkable");
        assert_eq!(rule["expr"], serde_json::Value::Null);
        assert_eq!(
            serde_json::from_value::<ConditionRule>(rule).unwrap(),
            not_checkable()
        );
        let count = Expr::ValueCount {
            path: tag_path(".. (300A,00E0)"),
            compare: Compare::AtMost,
            count: 2,
        };
        let json = serde_json::to_value(&count).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "op": "value_count", "path": ["..", "(300A,00E0)"], "compare": "at_most",
                "count": 2
            })
        );
        assert_eq!(serde_json::from_value::<Expr>(json).unwrap(), count);
        assert_eq!(
            serde_json::to_value(gantry_worklist_row()).unwrap()["type"],
            "1C"
        );
    }

    /// RT Plan's reference to its structure set.
    fn structure_set_reference() -> Reference {
        Reference {
            iod: "A.20.3-1".into(),
            iod_name: "RT Plan".into(),
            module: "C.8-46".into(),
            path: vec!["(300C,0060)".into(), "(0008,1155)".into()],
            tag: "(0008,1155)".into(),
            keyword: "ReferencedSOPInstanceUID".into(),
            target: ReferenceTarget::SopInstance,
            retired: false,
            occurrence: 1,
            table: "10-11".into(),
            source: source("PS3.3"),
        }
    }

    fn class_exclusion() -> ReferenceExclusion {
        ReferenceExclusion {
            id: "10-11|(0008,1150)".into(),
            table: "10-11".into(),
            tag: "(0008,1150)".into(),
            keyword: "ReferencedSOPClassUID".into(),
            reason: "A SOP Class UID, which regeneration never changes.".into(),
            source: source("PS3.3"),
        }
    }

    #[test]
    fn sound_references_and_exclusions_have_no_violations() {
        assert_eq!(structure_set_reference().violations(), Vec::<String>::new());
        assert_eq!(class_exclusion().violations(), Vec::<String>::new());
        let repeat = Reference {
            occurrence: 2,
            ..structure_set_reference()
        };
        assert_eq!(repeat.violations(), Vec::<String>::new());
    }

    #[test]
    fn references_and_exclusions_are_keyed_as_the_schema_says() {
        assert_eq!(
            structure_set_reference().key(),
            "A.20.3-1|C.8-46|(300C,0060)/(0008,1155)"
        );
        let repeat = Reference {
            occurrence: 2,
            ..structure_set_reference()
        };
        assert_eq!(repeat.key(), "A.20.3-1|C.8-46|(300C,0060)/(0008,1155)#2");
        assert_eq!(structure_set_reference().edition(), "2026c");
        assert_eq!(structure_set_reference().table(), "10-11");
        assert_eq!(class_exclusion().key(), "para_9", "the cited xml:id");
        let twice = dataset(vec![class_exclusion(), class_exclusion()], &["10-11"]);
        assert_eq!(twice.violations().len(), 1, "one row excluded twice");
    }

    #[test]
    fn a_reference_with_a_bad_field_is_a_violation() {
        let cases: [Case<Reference>; 13] = [
            ("iod", |r| r.iod = "A 20".into()),
            ("module", |r| r.module = "sect_C.8.8.10".into()),
            ("table", |r| r.table = "table_10-11".into()),
            ("iod name", |r| r.iod_name = "RT  Plan".into()),
            ("no iod name", |r| r.iod_name.clear()),
            ("no path", |r| r.path.clear()),
            ("path tag", |r| r.path[0] = "300C,0060".into()),
            ("tag", |r| r.tag = "(0008,1155".into()),
            ("path ends in another tag", |r| r.tag = "(0008,1150)".into()),
            ("keyword", |r| {
                r.keyword = "Referenced SOP Instance UID".into()
            }),
            ("occurrence", |r| r.occurrence = 0),
            ("wrong part", |r| r.source.part = "PS3.6".into()),
            ("xml:id", |r| r.source.xml_id = "para 9".into()),
        ];
        for (what, change) in cases {
            let mut row = structure_set_reference();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_reference_exclusion_with_a_bad_field_is_a_violation() {
        let cases: [Case<ReferenceExclusion>; 9] = [
            ("an id of another table", |r| {
                r.id = "10-3|(0008,1150)".into()
            }),
            ("an id without a path", |r| r.id = "10-11|".into()),
            ("an id of another tag", |r| {
                r.id = "10-11|(0008,1155)".into()
            }),
            ("table", |r| r.table = "10 11".into()),
            ("tag", |r| r.tag = "0008,1150".into()),
            ("keyword", |r| r.keyword = "_class".into()),
            ("no reason", |r| r.reason.clear()),
            ("unclean reason", |r| r.reason = "A class\nUID.".into()),
            ("edition", |r| r.source.edition = "2026".into()),
        ];
        for (what, change) in cases {
            let mut row = class_exclusion();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let repeat = ReferenceExclusion {
            id: "10-11|(0008,1150)#2".into(),
            ..class_exclusion()
        };
        assert_eq!(repeat.violations(), Vec::<String>::new());
    }

    #[test]
    fn references_and_exclusions_load_only_with_their_fields() {
        let sound = serde_json::to_value(structure_set_reference()).unwrap();
        assert_eq!(sound["target"], "sop_instance");
        assert_eq!(
            serde_json::from_value::<Reference>(sound.clone()).unwrap(),
            structure_set_reference()
        );
        let mut extra = sound.clone();
        extra["reviewed"] = true.into();
        assert!(serde_json::from_value::<Reference>(extra).is_err());
        for field in [
            "iod",
            "iod_name",
            "module",
            "path",
            "tag",
            "keyword",
            "target",
            "retired",
            "occurrence",
            "table",
            "source",
        ] {
            let mut missing = sound.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<Reference>(missing).is_err(),
                "without {field}"
            );
        }
        let mut target = sound.clone();
        target["target"] = "sop_class".into();
        assert!(serde_json::from_value::<Reference>(target).is_err());
        for (target, text) in [
            (ReferenceTarget::Series, "series"),
            (ReferenceTarget::Study, "study"),
            (ReferenceTarget::FrameOfReference, "frame_of_reference"),
        ] {
            assert_eq!(serde_json::to_value(target).unwrap(), text);
        }

        let sound = serde_json::to_value(class_exclusion()).unwrap();
        assert_eq!(
            serde_json::from_value::<ReferenceExclusion>(sound.clone()).unwrap(),
            class_exclusion()
        );
        let mut extra = sound.clone();
        extra["target"] = "study".into();
        assert!(serde_json::from_value::<ReferenceExclusion>(extra).is_err());
        for field in ["id", "table", "tag", "keyword", "reason", "source"] {
            let mut missing = sound.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<ReferenceExclusion>(missing).is_err(),
                "without {field}"
            );
        }
    }

    fn gantry_angle_source() -> SourceText {
        SourceText {
            part: "PS3.3".into(),
            xml_id: "para_9".into(),
            table: "C.8-50".into(),
            location: "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)".into(),
            text: vec![">>Gantry Angle | (300A,011E) | 1C | Required if so.".into()],
            rules: vec!["conditions:C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)".into()],
            edition: "2026c".into(),
        }
    }

    #[test]
    fn a_sound_source_text_has_no_violations_and_is_keyed_by_part_and_xml_id() {
        assert_eq!(gantry_angle_source().violations(), Vec::<String>::new());
        assert_eq!(gantry_angle_source().key(), "PS3.3|para_9");
        assert_eq!(gantry_angle_source().table(), "C.8-50");
        let vr = SourceText {
            part: "PS3.5".into(),
            table: "6.2-1".into(),
            location: "6.2-1|DS".into(),
            rules: vec!["vr:DS".into()],
            ..gantry_angle_source()
        };
        assert_eq!(vr.violations(), Vec::<String>::new());
    }

    #[test]
    fn a_source_text_with_a_bad_field_is_a_violation() {
        let cases: [Case<SourceText>; 12] = [
            ("part", |r| r.part = "PS3.6".into()),
            ("xml:id", |r| r.xml_id = "para 9".into()),
            ("table", |r| r.table = "table_C.8-50".into()),
            ("location in another table", |r| {
                r.location = "C.8-51|(300A,011E)".into()
            }),
            ("location without a key", |r| r.location = "C.8-50|".into()),
            ("no text", |r| r.text.clear()),
            ("empty text", |r| r.text.push(String::new())),
            ("unclean text", |r| r.text[0] = "Gantry  Angle".into()),
            ("no rules", |r| r.rules.clear()),
            ("unknown rules file", |r| {
                r.rules[0] = "iods:A.20.3-1".into()
            }),
            ("unsorted rules", |r| r.rules.insert(0, "vr:DS".into())),
            ("a rule twice", |r| r.rules.push(r.rules[0].clone())),
        ];
        for (what, change) in cases {
            let mut row = gantry_angle_source();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let mut extra = serde_json::to_value(gantry_angle_source()).unwrap();
        extra["status"] = "coded".into();
        assert!(serde_json::from_value::<SourceText>(extra).is_err());
    }

    #[test]
    fn the_edition_diff_heading_reads_back_its_new_edition() {
        let both = edition_diff_heading(Some("2026c"), "2027a");
        assert_eq!(both, "# Edition diff: 2026c to 2027a");
        assert_eq!(edition_diff_new_edition(&both), Some("2027a"));
        let first = edition_diff_heading(None, "2026c");
        assert_eq!(first, "# Edition diff: 2026c, no earlier edition");
        assert_eq!(edition_diff_new_edition(&first), Some("2026c"));
        for bad in [
            "",
            "# Edition diff",
            "# Edition diff: 2026c",
            "# Edition diff: 2026c to",
            "# Edition diff: 2026 to 2027a",
            "# Edition diff: 2026c to 2027a ",
            "## Edition diff: 2026c to 2027a",
            "# Edition diff: , no earlier edition",
        ] {
            assert_eq!(edition_diff_new_edition(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn attribute_keys_name_their_table_and_a_path_of_tags() {
        assert!(is_attribute_key("10-11|(0008,1150)", "10-11"));
        assert!(is_attribute_key(
            "C.8-50|(300A,00B0)/(300A,011E)#2",
            "C.8-50"
        ));
        assert!(!is_attribute_key("10-11|(0008,1150)", "10-3"));
        assert!(!is_attribute_key("10-11|", "10-11"));
        assert!(!is_attribute_key("10-11", "10-11"));
        assert!(!is_attribute_key("10-11|0008,1150", "10-11"));
    }

    #[test]
    fn paths_are_read_with_their_anchor() {
        assert_eq!(
            parse_path(&tag_path("(300A,011E)")),
            Some((Anchor::Up(0), 0x300A_011E))
        );
        assert_eq!(
            parse_path(&tag_path(".. .. (300A,000C)")),
            Some((Anchor::Up(2), 0x300A_000C))
        );
        assert_eq!(
            parse_path(&tag_path("/ (300A,0202)")),
            Some((Anchor::Root, 0x300A_0202))
        );
        for bad in ["", "..", "(300a,011e)", "/ .. (300A,0202)", "x (300A,0202)"] {
            assert_eq!(parse_path(&tag_path(bad)), None, "{bad}");
        }
        assert_eq!(parse_path(&[]), None);
    }

    #[test]
    fn an_expression_reaches_as_far_up_as_its_deepest_path() {
        assert_eq!(equals("(300E,0002)", "APPROVED").reach(), 0);
        assert_eq!(equals(".. .. (300A,000C)", "PATIENT").reach(), 2);
        assert_eq!(equals("/ (300A,000C)", "PATIENT").reach(), 0);
        let inside = |path: &str, inner: &str| Expr::AnyItem {
            path: tag_path(path),
            expr: Box::new(equals(inner, "1")),
        };
        // The items of a sequence in this item are one level down.
        assert_eq!(inside("(3010,002E)", "(0008,0100)").reach(), 0);
        assert_eq!(inside("(3010,002E)", ".. (300A,00D0)").reach(), 0);
        assert_eq!(inside("(3010,002E)", ".. .. (300A,00D0)").reach(), 1);
        assert_eq!(inside(".. (3010,002E)", "(0008,0100)").reach(), 1);
        assert_eq!(inside(".. (3010,002E)", ".. .. (300A,00D0)").reach(), 2);
        assert_eq!(inside("/ (3010,002E)", ".. .. (300A,00D0)").reach(), 0);
        let both = Expr::Or {
            exprs: vec![
                equals(".. (300A,00E0)", "1"),
                Expr::Not {
                    expr: Box::new(equals(".. .. .. (300A,000C)", "1")),
                },
            ],
        };
        assert_eq!(both.reach(), 3);
    }

    /// A coded TPPC rule: Primary Dosimeter Unit of each beam is MU.
    fn dosimeter_unit() -> ProfileRule {
        ProfileRule {
            id: "TPPC:042".into(),
            profile: Profile::Tppc,
            iods: vec!["A.20.3-1".into()],
            path: tag_path("(300A,00B0) (300A,00B3)"),
            table: "RO TF-3".into(),
            section: "7.4.4.1".into(),
            summary: "Every beam technique: Primary Dosimeter Unit is MU".into(),
            status: ConditionStatus::Coded,
            expr: Some(Expr::Or {
                exprs: vec![
                    Expr::ValueCount {
                        path: tag_path("(300A,00B3)"),
                        compare: Compare::Exactly,
                        count: 0,
                    },
                    equals("(300A,00B3)", "MU"),
                ],
            }),
            reason: String::new(),
        }
    }

    /// A BRTO-II rule that is not checkable.
    fn same_patient_name() -> ProfileRule {
        ProfileRule {
            id: "BRTO-II:007".into(),
            profile: Profile::BrtoIi,
            iods: vec!["A.19.3-1".into(), "A.20.3-1".into()],
            path: tag_path("(0010,0010)"),
            table: "RO TF-3".into(),
            section: "7.4.1.1.1".into(),
            summary: "Patient's Name is the same in every object of the study".into(),
            status: ConditionStatus::NotCheckable,
            expr: None,
            reason: "It compares this object with another object.".into(),
        }
    }

    #[test]
    fn sound_profile_rules_have_no_violations() {
        assert_eq!(dosimeter_unit().violations(), Vec::<String>::new());
        assert_eq!(same_patient_name().violations(), Vec::<String>::new());
        let mut dataset = dataset(
            vec![dosimeter_unit(), same_patient_name()],
            &IHE_RO_DOCUMENTS,
        );
        dataset.part = IHE_RO_PART.into();
        assert_eq!(dataset.violations(), Vec::<String>::new());
        dataset.rows.push(dosimeter_unit());
        assert_eq!(dataset.violations().len(), 1, "TPPC:042 twice");
        dataset.rows.pop();
        dataset.edition = "2027a".into();
        assert_eq!(
            dataset.violations().len(),
            2,
            "a row is stamped with the DICOM edition the crate bundles"
        );
    }

    #[test]
    fn a_profile_rule_with_a_bad_field_is_a_violation() {
        let cases: [Case<ProfileRule>; 18] = [
            ("an id of another profile", |r| r.id = "BRTO-II:042".into()),
            ("an id without a number", |r| r.id = "TPPC:".into()),
            ("an id of two digits", |r| r.id = "TPPC:42".into()),
            ("no IOD", |r| r.iods.clear()),
            ("an IOD that is not a label", |r| {
                r.iods = vec!["RT Plan".into()]
            }),
            ("an IOD twice", |r| r.iods.push("A.20.3-1".into())),
            ("no path", |r| r.path.clear()),
            ("a path with an anchor", |r| {
                r.path = tag_path(".. (300A,00B3)")
            }),
            ("a repeating tag", |r| r.path = tag_path("(60xx,3000)")),
            ("a document that is not cited", |r| {
                r.table = "RO TF-4".into()
            }),
            ("no section", |r| r.section.clear()),
            ("a section that is not a number", |r| {
                r.section = "7.4.4.1.x".into()
            }),
            ("a section ending in a dot", |r| r.section = "7.4.".into()),
            ("a summary of two lines", |r| {
                r.summary = "Primary Dosimeter Unit\nis MU".into()
            }),
            ("no summary", |r| r.summary.clear()),
            ("coded without an expression", |r| r.expr = None),
            ("coded with a reason", |r| r.reason = "Because.".into()),
            ("a bad expression", |r| {
                r.expr = Some(equals("(300A,00B0) (300A,00B3)", "MU"))
            }),
        ];
        for (what, change) in cases {
            let mut rule = dosimeter_unit();
            change(&mut rule);
            assert!(!rule.violations().is_empty(), "{what}");
        }
        let cases: [Case<ProfileRule>; 3] = [
            ("not checkable without a reason", |r| r.reason.clear()),
            ("not checkable with an expression", |r| {
                r.expr = Some(equals("(0010,0010)", "DOE^JANE"))
            }),
            ("coded without an expression", |r| {
                r.status = ConditionStatus::Coded;
                r.reason.clear();
            }),
        ];
        for (what, change) in cases {
            let mut rule = same_patient_name();
            change(&mut rule);
            assert!(!rule.violations().is_empty(), "{what}");
        }
    }

    #[test]
    fn a_profile_rule_with_an_unknown_or_missing_field_or_value_does_not_load() {
        let sound = serde_json::to_value(dosimeter_unit()).unwrap();
        assert_eq!(
            serde_json::from_value::<ProfileRule>(sound.clone()).unwrap(),
            dosimeter_unit()
        );
        let mut extra = sound.clone();
        extra["xml_id"] = "para_1".into();
        assert!(
            serde_json::from_value::<ProfileRule>(extra).is_err(),
            "an unknown field"
        );
        let mut quoted = sound.clone();
        quoted["text"] = "Shall be MU.".into();
        assert!(
            serde_json::from_value::<ProfileRule>(quoted).is_err(),
            "the requirement's wording is kept in the text folder"
        );
        for field in [
            "id", "profile", "iods", "path", "table", "section", "summary", "status", "expr",
            "reason",
        ] {
            let mut missing = sound.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<ProfileRule>(missing).is_err(),
                "without {field}"
            );
        }
        for (field, value) in [
            ("profile", "CDEB"),
            ("profile", "TDW-II"),
            ("profile", "tppc"),
            ("status", "draft"),
        ] {
            let mut unknown = sound.clone();
            unknown[field] = value.into();
            assert!(
                serde_json::from_value::<ProfileRule>(unknown).is_err(),
                "{field} {value}"
            );
        }
        let mut op = sound.clone();
        op["expr"]["exprs"][1]["op"] = "matches".into();
        assert!(
            serde_json::from_value::<ProfileRule>(op).is_err(),
            "an unknown operation"
        );
        let mut node = sound;
        node["expr"]["exprs"][1]["tag"] = "(300A,00B3)".into();
        assert!(
            serde_json::from_value::<ProfileRule>(node).is_err(),
            "an unknown field in an expression"
        );
    }

    #[test]
    fn a_profile_is_stored_and_known_by_its_id() {
        for profile in Profile::ALL {
            assert_eq!(
                serde_json::to_value(profile).unwrap(),
                serde_json::Value::from(profile.id())
            );
            assert_eq!(Profile::from_id(profile.id()), Some(profile));
            assert!(!profile.title().is_empty());
        }
        let ids: Vec<&str> = Profile::ALL.iter().map(|p| p.id()).collect();
        assert_eq!(ids, ["BRTO-II", "MMRO-III", "TPPC"]);
        assert_eq!(Profile::from_id("CDEB"), None);
        assert_eq!(Profile::from_id("TDW-II"), None);
        let rule = serde_json::to_value(same_patient_name()).unwrap();
        assert_eq!(rule["profile"], "BRTO-II");
        assert_eq!(rule["status"], "not_checkable");
        assert_eq!(rule["expr"], serde_json::Value::Null);
    }

    #[test]
    fn section_numbers_are_recognised() {
        for good in ["3", "3.17.4.1.2", "7.4.4.1.14"] {
            assert!(is_section(good), "{good}");
        }
        for bad in ["", "7.", ".7", "7..4", "7.4a", "§ 7.4", "RO TF-3 7.4"] {
            assert!(!is_section(bad), "{bad}");
        }
    }

    fn patient_module_section() -> TableSection {
        TableSection {
            table: "C.7-1".into(),
            section: "C.7.1.1".into(),
            edition: "2026c".into(),
            xml_id: "table_C.7-1".into(),
        }
    }

    #[test]
    fn a_table_section_is_keyed_by_its_table_and_checked() {
        let row = patient_module_section();
        assert_eq!(row.key(), "C.7-1");
        assert_eq!(row.violations(), Vec::<String>::new());
        assert_eq!(
            dataset(vec![row.clone()], &["C.7-1"]).violations(),
            Vec::<String>::new()
        );
        let cases: [Case<TableSection>; 4] = [
            ("table", |r| r.table = "Table C.7-1".into()),
            ("no section", |r| r.section.clear()),
            ("section", |r| r.section = "sect_C.7.1.1".into()),
            ("xml:id", |r| r.xml_id = "table C.7-1".into()),
        ];
        for (what, change) in cases {
            let mut row = patient_module_section();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let mut extra = serde_json::to_value(patient_module_section()).unwrap();
        extra["title"] = "Patient Module Attributes".into();
        assert!(serde_json::from_value::<TableSection>(extra).is_err());
    }

    #[test]
    fn section_labels_are_recognised() {
        for good in ["C.7.1.1", "10.15", "8.8", "A.20.3", "C", "10", "C.7.6.4b"] {
            assert!(is_section_label(good), "{good}");
        }
        for bad in [
            "", "C.", ".7", "C..1", "c.7", "CC.1", "C.a", "C.7B", "sect_C.7", "C.7 ",
        ] {
            assert!(!is_section_label(bad), "{bad}");
        }
    }

    fn quoted() -> QuotedText {
        QuotedText {
            key: "TPPC:042".into(),
            text: "A requirement, on one line.".into(),
            edition: "2026c".into(),
            table: "RO TF-3".into(),
        }
    }

    #[test]
    fn quoted_text_is_keyed_as_its_row_and_checked() {
        assert_eq!(quoted().key(), "TPPC:042");
        assert_eq!(quoted().violations(), Vec::<String>::new());
        let cases: [Case<QuotedText>; 4] = [
            ("no key", |r| r.key.clear()),
            ("no text", |r| r.text.clear()),
            ("two lines", |r| r.text = "One\nTwo".into()),
            ("stray spaces", |r| r.text = "One  two".into()),
        ];
        for (what, change) in cases {
            let mut row = quoted();
            change(&mut row);
            assert!(!row.violations().is_empty(), "{what}");
        }
        let twice = dataset(vec![quoted(), quoted()], &["RO TF-3"]);
        assert_eq!(twice.violations().len(), 1, "one text per row");
    }

    #[test]
    fn the_base_url_is_the_editions_folder() {
        let pin = |source: &str| Pin {
            edition: "2026c".into(),
            source: source.into(),
            parts: Vec::new(),
        };
        assert_eq!(
            pin("https://dicom.nema.org/medical/dicom/2026c/source/docbook/").base_url(),
            "https://dicom.nema.org/medical/dicom/2026c/"
        );
        assert_eq!(
            pin("https://mirror.example/dicom/2026c/source/docbook/").base_url(),
            "https://mirror.example/dicom/2026c/"
        );
        assert_eq!(
            pin("https://elsewhere.example/docbook/").base_url(),
            "https://dicom.nema.org/medical/dicom/2026c/"
        );
    }
}
