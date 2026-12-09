// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bundled DICOM Standard data for SigilEdit: the data dictionary, UIDs and
//! the other datasets extracted from one pinned edition of the Standard.
//!
//! This is a core crate. It is usable on its own, outside SigilEdit, and
//! other crates reach it only through its public API. It does not depend on
//! the UI (Slint) or on any other SigilEdit crate's internals.
//!
//! The datasets are JSON files in this crate's `data` folder, written by the
//! `standard-extract` tool from the DocBook XML of the edition recorded in
//! `data/edition.json`, and compiled into the crate. Nothing is read from
//! disk or the network at run time. Every row carries the edition and the
//! `xml:id` of its source in the DocBook XML.
//!
//! - [`elements`]: PS3.6 Tables 6-1, 7-1, 8-1 and 9-1, the data dictionary.
//! - [`uids`]: PS3.6 Table A-1, the registry of DICOM unique identifiers.
//! - [`iods`]: PS3.3 Annex A, each IOD's modules and functional group macros
//!   with their usage (M, C, U) and condition.
//! - [`modules`]: the attribute rows of every PS3.3 module and macro table,
//!   with nesting depth, tag and Type. Macro includes are rows of their own;
//!   [`expand_module`], [`locate`] and [`attributes_at`] expand them.
//! - [`values`]: the enumerated values and defined terms of the attributes of
//!   those tables.
//! - [`sop_classes`]: PS3.4 Table B.5-1, each Storage SOP Class with its IOD
//!   and the modality the IOD fixes.
//! - [`deid`]: PS3.15 Table E.1-1, the action of the Basic Application Level
//!   Confidentiality Profile and of each of its options on each attribute,
//!   as the table writes them. Applying them is not this crate's job.
//! - [`sections`]: the PS3.3 section that holds each module, macro and IOD
//!   table, so [`citation_of`] can cite an attribute by part, section and
//!   table, with a link to its page on dicom.nema.org.
//! - [`context_groups`]: the coded values of the PS3.16 context groups the
//!   RT IODs' modules reference ([`schema::RT_IODS`]), and of the groups
//!   those include; [`context_group_codes`] expands the includes.
//! - [`worklist`]: every 1C and 2C attribute of the IODs whose conditions are
//!   hand-coded ([`schema::CONDITION_IODS`]), at each place it can be.
//!
//! # The Standard's text
//!
//! Text quoted from the DICOM Standard or the IHE-RO Technical Framework is
//! kept apart from the structured data, in this crate's `text` folder, and
//! compiled in only with the `standard-text` feature, which is off by
//! default: the permission to reproduce it is not settled, and the folder
//! is left out of the public repository (`PUBLIC-EXCLUDE`). Each text is
//! keyed as the row it belongs to, and found through a lookup that gives
//! `None` without the feature ([`has_text`] says whether it is on):
//!
//! - [`description_of`]: the definition text of an attribute row of
//!   [`modules`], as plain paragraphs (`text/descriptions.json`). It also
//!   holds the condition of each [`worklist`] row: [`worklist_condition`].
//! - [`iod_condition`]: the text after the usage letter of an [`iods`] row
//!   (`text/iod_conditions.json`).
//! - [`rule_condition`]: the sentence a [`condition_rules`] rule codes
//!   (`text/rule_conditions.json`).
//! - [`profile_text`]: an IHE-RO requirement as the Technical Framework
//!   words it (`text/ihe_ro.json`).
//!
//! Without the text, an app shows the [`Citation`] instead.
//!
//! Four rule tables are hand-coded rather than extracted, in the crate's
//! `rules` folder, each row citing its source in the Standard by edition,
//! part and `xml:id`; `standard-extract extract` checks the citations
//! against the pinned XML:
//!
//! - [`vr`]: PS3.5 Table 6.2-1, the length, characters and form of each VR,
//!   and checks of a typed value against them.
//! - [`charset`]: PS3.3 Tables C.12-2 to C.12-5, each Specific Character Set
//!   Defined Term with the character sets it designates, and the decoder and
//!   encoder of each.
//! - [`condition`]: the conditions of the 1C and 2C attributes of the
//!   [`worklist`], each coded as an expression or marked not checkable
//!   ([`condition_rules`]), and their evaluation on a data set.
//! - [`references`]: the reference map, curated by hand: each place in the
//!   IODs of [`schema::REFERENCE_IODS`] where an attribute holds the UID of
//!   another SOP Instance, Series, Study or Frame of Reference, with the
//!   candidates left out of it and why ([`reference_exclusions`]).
//!
//! A fifth hand-coded table, [`profile`], is not drawn from the DICOM
//! Standard: the content requirements of the IHE-RO profiles BRTO-II,
//! MMRO-III and TPPC (requirement 13.1), each cited by its section of the
//! IHE-RO Technical Framework, Revision 3.0, and coded with the expressions
//! of [`condition`] or marked not checkable ([`profile_rules`]).
//!
//! Two files are never compiled in, since nothing reads them at run time:
//! `text/sources.json`, the Standard's text at each `xml:id` the rules cite
//! ([`SourceText`]), and `data/edition-diff.md`, the report of what changed
//! since the previous edition, which `standard-extract diff` writes from the
//! dataset files and which cites the text that changed without quoting it.
//! A unit test fails if the report was not written for the pinned edition.
//!
//! A module or macro is identified by the label of its PS3.3 table, such as
//! `C.8-50` for the RT Beams Module, and an attribute in it by its path of
//! tags inside that table.

pub mod charset;
pub mod condition;
pub mod module;
pub mod profile;
pub mod schema;
pub mod tag;
pub mod vr;

#[cfg(test)]
mod test_tree;

use std::collections::HashMap;
use std::sync::OnceLock;

pub use charset::SpecificCharacterSet;
pub use condition::{Attribute, AttributeTree, evaluate};
pub use module::{Location, ModuleIndex};
pub use profile::{
    IHE_RO_FILES, IHE_RO_SOURCE, ihe_ro_document_url, profile_rule, profile_rules,
    profile_rules_for,
};
pub use schema::{
    AttributeValue, CharacterSetTerm, CodeElement, Codec, Compare, ConditionRule, ConditionStatus,
    ContextGroupCode, ContextGroupRowKind, Dataset, DeidOption, DeidRow, Description, Designation,
    Element, Expr, Format, Iod, IodRowKind, LengthUnit, ModuleAttribute, ModuleRowKind, Padding,
    Pin, PinnedPart, Profile, ProfileRule, QuotedText, Reference, ReferenceExclusion,
    ReferenceTarget, Repertoire, SopClass, Source, SourceText, TableSection, Uid, UidKind,
    ValueKind, VrRule, WorklistRow,
};
pub use tag::TagPattern;

/// The edition of the DICOM Standard the bundled datasets come from.
pub const EDITION: &str = "2026c";

/// The edition pin: the edition and a SHA-256 of each XML part used.
pub const PIN_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/edition.json"));
/// The `elements` dataset as stored.
pub const ELEMENTS_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/elements.json"));
/// The `uids` dataset as stored.
pub const UIDS_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/uids.json"));
/// The `iods` dataset as stored.
pub const IODS_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/iods.json"));
/// The `modules` dataset as stored.
pub const MODULES_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/modules.json"));
/// The `sop_classes` dataset as stored.
pub const SOP_CLASSES_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/data/sop_classes.json"
));
/// The `values` dataset as stored.
pub const VALUES_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/values.json"));
/// The `deid` dataset as stored.
pub const DEID_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/deid.json"));
/// The `sections` dataset as stored: the section of each table.
pub const SECTIONS_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/sections.json"));
/// The `descriptions` text as stored, with the `standard-text` feature.
#[cfg(feature = "standard-text")]
pub const DESCRIPTIONS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/text/descriptions.json"
));
/// The conditions of the `iods` rows as stored, with the `standard-text`
/// feature.
#[cfg(feature = "standard-text")]
pub const IOD_CONDITIONS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/text/iod_conditions.json"
));
/// The condition sentences of the hand-coded condition rules as stored, with
/// the `standard-text` feature.
#[cfg(feature = "standard-text")]
pub const RULE_CONDITIONS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/text/rule_conditions.json"
));
/// The IHE-RO requirements as the Technical Framework words them, as
/// stored, with the `standard-text` feature.
#[cfg(feature = "standard-text")]
pub const PROFILE_TEXT_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/text/ihe_ro.json"));
/// The `context_groups` dataset as stored.
pub const CONTEXT_GROUPS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/data/context_groups.json"
));
/// The `worklist_1c2c` dataset as stored: the 1C and 2C attributes of the
/// IODs whose conditions are hand-coded.
pub const WORKLIST_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/data/worklist_1c2c.json"
));
/// The hand-coded VR rules of PS3.5 Table 6.2-1, as stored.
pub const VR_RULES_JSON: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/rules/vr.json"));
/// The hand-coded Specific Character Set terms of PS3.3 Tables C.12-2 to
/// C.12-5, as stored.
pub const CHARSETS_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/rules/charsets.json"));
/// The hand-coded conditions of 1C and 2C attributes, as stored.
pub const CONDITIONS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/rules/conditions.json"
));
/// The hand-curated reference map, as stored.
pub const REFERENCES_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/rules/references.json"
));
/// The candidates of the reference map left out of it, as stored.
pub const REFERENCE_EXCLUSIONS_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/rules/reference_exclusions.json"
));
/// The hand-coded IHE-RO profile rules, as stored.
pub const PROFILE_RULES_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/rules/ihe_ro.json"));

/// The Shared Functional Groups Sequence, whose item holds the functional
/// group macros every frame shares.
pub const SHARED_FUNCTIONAL_GROUPS: u32 = 0x5200_9229;
/// The Per-Frame Functional Groups Sequence, with one item of functional
/// group macros per frame.
pub const PER_FRAME_FUNCTIONAL_GROUPS: u32 = 0x5200_9230;

/// The edition pin the bundled datasets were built from.
pub fn pin() -> &'static Pin {
    static PIN: OnceLock<Pin> = OnceLock::new();
    PIN.get_or_init(|| serde_json::from_str(PIN_JSON).expect("data/edition.json is a pin"))
}

/// The data dictionary, built once on first use.
struct Dictionary {
    dataset: Dataset<Element>,
    by_tag: HashMap<u32, usize>,
    /// The repeating-group and repeating-element rows, most specific first.
    patterns: Vec<(TagPattern, usize)>,
    by_keyword: HashMap<String, usize>,
}

fn dictionary() -> &'static Dictionary {
    static DICTIONARY: OnceLock<Dictionary> = OnceLock::new();
    DICTIONARY.get_or_init(|| {
        let dataset: Dataset<Element> =
            serde_json::from_str(ELEMENTS_JSON).expect("data/elements.json is an elements dataset");
        let mut by_tag = HashMap::new();
        let mut patterns = Vec::new();
        let mut by_keyword = HashMap::new();
        for (index, element) in dataset.rows.iter().enumerate() {
            if let Some(pattern) = element.tag_pattern() {
                if pattern.is_exact() {
                    by_tag.insert(pattern.value, index);
                } else {
                    patterns.push((pattern, index));
                }
            }
            if !element.keyword.is_empty() {
                by_keyword.insert(element.keyword.clone(), index);
            }
        }
        patterns.sort_by_key(|(pattern, _)| std::cmp::Reverse(pattern.fixed_digits()));
        Dictionary {
            dataset,
            by_tag,
            patterns,
            by_keyword,
        }
    })
}

/// Every row of PS3.6 Tables 6-1, 7-1, 8-1 and 9-1, in the order the tables give
/// them.
pub fn elements() -> &'static [Element] {
    &dictionary().dataset.rows
}

/// The dictionary entry for `tag` (group in the high 16 bits): its own row,
/// or else the most specific repeating row it belongs to, such as
/// `(60xx,3000)` for `(6002,3000)`. Private tags (odd groups) have no entry:
/// PS3.6 defines none, and repeating groups are even only.
pub fn element(tag: u32) -> Option<&'static Element> {
    let dictionary = dictionary();
    if let Some(&index) = dictionary.by_tag.get(&tag) {
        return Some(&dictionary.dataset.rows[index]);
    }
    if tag::is_private(tag) {
        return None;
    }
    dictionary
        .patterns
        .iter()
        .find(|(pattern, _)| pattern.matches(tag))
        .map(|&(_, index)| &dictionary.dataset.rows[index])
}

/// The dictionary entry whose keyword is exactly `keyword`, such as
/// `GantryAngle`.
pub fn element_by_keyword(keyword: &str) -> Option<&'static Element> {
    let dictionary = dictionary();
    dictionary
        .by_keyword
        .get(keyword)
        .map(|&index| &dictionary.dataset.rows[index])
}

struct UidRegistry {
    dataset: Dataset<Uid>,
    by_uid: HashMap<String, usize>,
}

fn uid_registry() -> &'static UidRegistry {
    static REGISTRY: OnceLock<UidRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let dataset: Dataset<Uid> =
            serde_json::from_str(UIDS_JSON).expect("data/uids.json is a uids dataset");
        let by_uid = dataset
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.uid.clone(), index))
            .collect();
        UidRegistry { dataset, by_uid }
    })
}

/// Every row of PS3.6 Table A-1, in the order the table gives them.
pub fn uids() -> &'static [Uid] {
    &uid_registry().dataset.rows
}

/// The Table A-1 row for `uid`, such as `1.2.840.10008.1.2.1`. Trailing NUL
/// or space padding, as UIDs carry in a file, is ignored.
pub fn uid(uid: &str) -> Option<&'static Uid> {
    let registry = uid_registry();
    let uid = uid.trim_end_matches(['\0', ' ']);
    registry
        .by_uid
        .get(uid)
        .map(|&index| &registry.dataset.rows[index])
}

fn load<R: serde::de::DeserializeOwned>(json: &str, file: &str) -> Dataset<R> {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("data/{file} does not load: {e}"))
}

/// A file of the `text` folder, as [`load`] loads a dataset.
#[cfg(feature = "standard-text")]
fn load_text<R: serde::de::DeserializeOwned>(json: &str, file: &str) -> Dataset<R> {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("text/{file} does not load: {e}"))
}

fn modules_dataset() -> &'static Dataset<ModuleAttribute> {
    static MODULES: OnceLock<Dataset<ModuleAttribute>> = OnceLock::new();
    MODULES.get_or_init(|| load(MODULES_JSON, "modules.json"))
}

/// The bundled `modules` rows, found by table.
pub fn module_index() -> &'static ModuleIndex<'static> {
    static INDEX: OnceLock<ModuleIndex<'static>> = OnceLock::new();
    INDEX.get_or_init(|| ModuleIndex::new(&modules_dataset().rows))
}

/// Every row of every PS3.3 module and macro table, includes unexpanded,
/// table by table in the order of the Standard.
pub fn modules() -> &'static [ModuleAttribute] {
    &modules_dataset().rows
}

/// The rows of the module or macro table labelled `table`, such as
/// `C.8-50`, includes unexpanded.
pub fn module_rows(table: &str) -> Option<&'static [&'static ModuleAttribute]> {
    module_index().rows(table)
}

/// Every attribute of the module or macro table labelled `table`, with its
/// includes expanded: see [`ModuleIndex::expand`].
pub fn expand_module(table: &str) -> Option<Vec<Location<'static>>> {
    module_index().expand(table)
}

struct IodIndex {
    dataset: Dataset<Iod>,
    by_iod: HashMap<String, Vec<usize>>,
}

fn iod_index() -> &'static IodIndex {
    static INDEX: OnceLock<IodIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<Iod> = load(IODS_JSON, "iods.json");
        let mut by_iod: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, row) in dataset.rows.iter().enumerate() {
            by_iod.entry(row.iod.clone()).or_default().push(index);
        }
        IodIndex { dataset, by_iod }
    })
}

/// Every module and functional group macro of every PS3.3 Annex A IOD, IOD
/// by IOD in the order of the Standard.
pub fn iods() -> &'static [Iod] {
    &iod_index().dataset.rows
}

/// The modules, then the functional group macros, of the IOD whose module
/// table is labelled `iod_table`, such as `A.20.3-1` for RT Plan. Empty for
/// an unknown IOD.
pub fn iod_modules(iod_table: &str) -> Vec<&'static Iod> {
    let index = iod_index();
    index
        .by_iod
        .get(iod_table)
        .map(|rows| rows.iter().map(|&i| &index.dataset.rows[i]).collect())
        .unwrap_or_default()
}

/// Every place the attribute at `path` can be in an instance of the IOD
/// whose module table is labelled `iod_table`, with the module it is in.
///
/// `path` holds the tags from the top-level data set to the attribute, the
/// attribute last (group in the high 16 bits). The attribute of a functional
/// group macro is found under the Shared or Per-Frame Functional Groups
/// Sequence, and its location's path starts with that sequence. Repeating
/// tags such as `(60xx,3000)` match each tag of their family.
pub fn locate(iod_table: &str, path: &[u32]) -> Vec<(&'static Iod, Location<'static>)> {
    let mut found = Vec::new();
    for iod in iod_modules(iod_table) {
        let (prefix, rest) = match iod.kind {
            IodRowKind::Module => (None, path),
            IodRowKind::FunctionalGroup => match path.split_first() {
                Some((&SHARED_FUNCTIONAL_GROUPS, rest)) => (Some("(5200,9229)"), rest),
                Some((&PER_FRAME_FUNCTIONAL_GROUPS, rest)) => (Some("(5200,9230)"), rest),
                _ => continue,
            },
        };
        if rest.is_empty() {
            continue;
        }
        let Some(locations) = module_index().expand_to_depth(&iod.module_table, rest.len()) else {
            continue;
        };
        for mut location in locations {
            let matches = location.depth() + 1 == rest.len()
                && location.full_path().iter().zip(rest).all(|(text, &tag)| {
                    TagPattern::parse(text).is_some_and(|pattern| pattern.matches(tag))
                });
            if matches {
                if let Some(prefix) = prefix {
                    location.path.insert(0, prefix);
                }
                found.push((iod, location));
            }
        }
    }
    found
}

/// Every attribute that sits directly in one data set of an instance of the
/// IOD whose module table is labelled `iod_table`, with the module it is in:
/// the top-level data set when `sequences` is empty, otherwise an item of
/// the last of `sequences`, which hold the tags of the sequences from the
/// top-level data set to that item, outermost first.
///
/// At the top level only the IOD's modules count. The attributes of a
/// functional group macro are found in an item of the Shared or Per-Frame
/// Functional Groups Sequence and below it, and their locations' paths
/// start with that sequence, as [`locate`] gives them. Repeating tags such
/// as `(60xx,3000)` in a path match each tag of their family.
pub fn attributes_at(iod_table: &str, sequences: &[u32]) -> Vec<(&'static Iod, Location<'static>)> {
    let mut found = Vec::new();
    for iod in iod_modules(iod_table) {
        let (prefix, rest) = match iod.kind {
            IodRowKind::Module => (None, sequences),
            IodRowKind::FunctionalGroup => match sequences.split_first() {
                Some((&SHARED_FUNCTIONAL_GROUPS, rest)) => (Some("(5200,9229)"), rest),
                Some((&PER_FRAME_FUNCTIONAL_GROUPS, rest)) => (Some("(5200,9230)"), rest),
                _ => continue,
            },
        };
        let Some(locations) = module_index().expand_to_depth(&iod.module_table, rest.len() + 1)
        else {
            continue;
        };
        for mut location in locations {
            let matches = location.depth() == rest.len()
                && location.path.iter().zip(rest).all(|(text, &tag)| {
                    TagPattern::parse(text).is_some_and(|pattern| pattern.matches(tag))
                });
            if matches {
                if let Some(prefix) = prefix {
                    location.path.insert(0, prefix);
                }
                found.push((iod, location));
            }
        }
    }
    found
}

struct SopClassRegistry {
    dataset: Dataset<SopClass>,
    by_uid: HashMap<String, usize>,
}

fn sop_class_registry() -> &'static SopClassRegistry {
    static REGISTRY: OnceLock<SopClassRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let dataset: Dataset<SopClass> = load(SOP_CLASSES_JSON, "sop_classes.json");
        let by_uid = dataset
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.uid.clone(), index))
            .collect();
        SopClassRegistry { dataset, by_uid }
    })
}

/// Every Storage SOP Class of PS3.4 Table B.5-1, in the table's order.
pub fn sop_classes() -> &'static [SopClass] {
    &sop_class_registry().dataset.rows
}

/// The Table B.5-1 row for the SOP Class UID `uid`, with its IOD and
/// modality. Trailing NUL or space padding is ignored, as in [`uid`].
pub fn sop_class(uid: &str) -> Option<&'static SopClass> {
    let registry = sop_class_registry();
    let uid = uid.trim_end_matches(['\0', ' ']);
    registry
        .by_uid
        .get(uid)
        .map(|&index| &registry.dataset.rows[index])
}

struct ValueIndex {
    dataset: Dataset<AttributeValue>,
    /// The rows of each attribute: its table and its path joined with `/`.
    by_attribute: HashMap<(String, String), Vec<usize>>,
}

fn value_index() -> &'static ValueIndex {
    static INDEX: OnceLock<ValueIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<AttributeValue> = load(VALUES_JSON, "values.json");
        let mut by_attribute: HashMap<(String, String), Vec<usize>> = HashMap::new();
        for (index, row) in dataset.rows.iter().enumerate() {
            by_attribute
                .entry((row.table.clone(), row.path.join("/")))
                .or_default()
                .push(index);
        }
        ValueIndex {
            dataset,
            by_attribute,
        }
    })
}

/// Every enumerated value and defined term of every attribute of the PS3.3
/// module and macro tables.
pub fn values() -> &'static [AttributeValue] {
    &value_index().dataset.rows
}

/// The enumerated values and defined terms of the attribute row `row`, found
/// by its own table and path: an attribute's values belong to the table that
/// defines it, wherever that table is included.
pub fn values_of(row: &ModuleAttribute) -> Vec<&'static AttributeValue> {
    let index = value_index();
    index
        .by_attribute
        .get(&(row.table.clone(), row.full_path().join("/")))
        .map(|rows| rows.iter().map(|&i| &index.dataset.rows[i]).collect())
        .unwrap_or_default()
}

/// The enumerated values and defined terms of the attribute at `location`.
pub fn values_at(location: &Location) -> Vec<&'static AttributeValue> {
    values_of(location.row)
}

struct DeidTable {
    dataset: Dataset<DeidRow>,
    by_tag: HashMap<u32, usize>,
    /// The repeating-group rows, most specific first.
    patterns: Vec<(TagPattern, usize)>,
}

fn deid_table() -> &'static DeidTable {
    static TABLE: OnceLock<DeidTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let dataset: Dataset<DeidRow> = load(DEID_JSON, "deid.json");
        let mut by_tag = HashMap::new();
        let mut patterns = Vec::new();
        for (index, row) in dataset.rows.iter().enumerate() {
            if let Some(pattern) = row.tag_pattern() {
                if pattern.is_exact() {
                    by_tag.insert(pattern.value, index);
                } else {
                    patterns.push((pattern, index));
                }
            }
        }
        patterns.sort_by_key(|(pattern, _)| std::cmp::Reverse(pattern.fixed_digits()));
        DeidTable {
            dataset,
            by_tag,
            patterns,
        }
    })
}

/// Every row of PS3.15 Table E.1-1, in the table's order, each with the
/// Basic Profile's action code and each option's code as written. The row
/// of private attributes has the tag [`schema::DEID_PRIVATE_TAG`].
pub fn deid() -> &'static [DeidRow] {
    &deid_table().dataset.rows
}

/// The Table E.1-1 row for `tag` (group in the high 16 bits): its own row,
/// or else the most specific repeating row it belongs to, such as
/// `(60xx,3000)` for `(6002,3000)`. A private tag (odd group) finds no row
/// here: the table covers private attributes with the one row of
/// [`schema::DEID_PRIVATE_TAG`], which [`deid`] lists.
pub fn deid_row(tag: u32) -> Option<&'static DeidRow> {
    let table = deid_table();
    if let Some(&index) = table.by_tag.get(&tag) {
        return Some(&table.dataset.rows[index]);
    }
    if tag::is_private(tag) {
        return None;
    }
    table
        .patterns
        .iter()
        .find(|(pattern, _)| pattern.matches(tag))
        .map(|&(_, index)| &table.dataset.rows[index])
}

/// Whether the crate was built with the text quoted from the DICOM
/// Standard and the IHE-RO Technical Framework (the `standard-text`
/// feature, off by default). Without it, every text lookup ([`description_of`],
/// [`worklist_condition`], [`iod_condition`], [`rule_condition`],
/// [`profile_text`]) finds nothing, so a UI can tell "no text in this build"
/// from "no text for this row" and show the [`Citation`] instead.
pub const fn has_text() -> bool {
    cfg!(feature = "standard-text")
}

struct DescriptionIndex {
    rows: Vec<Description>,
    by_key: HashMap<String, usize>,
}

fn description_index() -> &'static DescriptionIndex {
    static INDEX: OnceLock<DescriptionIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        #[cfg(feature = "standard-text")]
        let rows = load_text::<Description>(DESCRIPTIONS_JSON, "descriptions.json").rows;
        #[cfg(not(feature = "standard-text"))]
        let rows: Vec<Description> = Vec::new();
        let by_key = rows
            .iter()
            .enumerate()
            .map(|(index, row)| (schema::Row::key(row), index))
            .collect();
        DescriptionIndex { rows, by_key }
    })
}

/// The definition text of every attribute row of the PS3.3 module and macro
/// tables, table by table in the order of the Standard. Empty without the
/// `standard-text` feature.
pub fn descriptions() -> &'static [Description] {
    &description_index().rows
}

/// The description whose key is `key`, the key of its `modules` row, such as
/// `C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)` for Gantry Angle. Always
/// `None` without the `standard-text` feature.
pub fn description(key: &str) -> Option<&'static Description> {
    let index = description_index();
    index.by_key.get(key).map(|&i| &index.rows[i])
}

/// The description of the attribute row `row`, from the table that defines
/// it, wherever that table is included. `None` for an include row, and
/// without the `standard-text` feature.
pub fn description_of(row: &ModuleAttribute) -> Option<&'static Description> {
    if row.kind != ModuleRowKind::Attribute {
        return None;
    }
    description(&schema::Row::key(row))
}

/// The `modules` row whose `xml_id` is `xml_id`, as a [`WorklistRow`] or a
/// [`ConditionRule`] cites it.
pub fn module_row_by_xml_id(xml_id: &str) -> Option<&'static ModuleAttribute> {
    static INDEX: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    let rows = modules();
    INDEX
        .get_or_init(|| {
            rows.iter()
                .enumerate()
                .map(|(index, row)| (row.xml_id.as_str(), index))
                .collect()
        })
        .get(xml_id)
        .map(|&index| &rows[index])
}

/// The condition text of the worklist row `row`: the whole description of
/// its attribute, of which the condition is a part. `None` without the
/// `standard-text` feature.
pub fn worklist_condition(row: &WorklistRow) -> Option<&'static [String]> {
    module_row_by_xml_id(&row.xml_id)
        .and_then(description_of)
        .map(|description| description.paragraphs.as_slice())
}

/// The texts of one file of the `text` folder made of [`QuotedText`] rows,
/// found by the key of the row each belongs to.
struct TextIndex {
    by_key: HashMap<String, String>,
}

impl TextIndex {
    fn new(rows: Vec<QuotedText>) -> Self {
        TextIndex {
            by_key: rows.into_iter().map(|row| (row.key, row.text)).collect(),
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.by_key.get(key).map(String::as_str)
    }
}

/// Loads one [`QuotedText`] file of the `text` folder, or nothing without
/// the `standard-text` feature.
macro_rules! text_index {
    ($json:ident, $file:literal) => {{
        static INDEX: OnceLock<TextIndex> = OnceLock::new();
        INDEX.get_or_init(|| {
            #[cfg(feature = "standard-text")]
            let rows = load_text::<QuotedText>($json, $file).rows;
            #[cfg(not(feature = "standard-text"))]
            let rows: Vec<QuotedText> = Vec::new();
            TextIndex::new(rows)
        })
    }};
}

/// The text after the usage letter of the `iods` row `iod`: the condition
/// of a `C` module, or a restriction the table adds to an `M` or `U` one.
/// `None` when the table gives none, and without the `standard-text`
/// feature.
pub fn iod_condition(iod: &Iod) -> Option<&'static str> {
    text_index!(IOD_CONDITIONS_JSON, "iod_conditions.json").get(&schema::Row::key(iod))
}

/// The sentence or sentences of the attribute's description that the
/// condition rule `rule` codes, as the Standard writes them. `None` without
/// the `standard-text` feature.
pub fn rule_condition(rule: &ConditionRule) -> Option<&'static str> {
    text_index!(RULE_CONDITIONS_JSON, "rule_conditions.json").get(&schema::Row::key(rule))
}

/// The IHE-RO requirement `rule` as the Technical Framework words it: the
/// sentence, or the row of a module table. `None` without the
/// `standard-text` feature; the rule's own `summary`, `reason` and
/// [`ProfileRule::citation`] stand in for it.
pub fn profile_text(rule: &ProfileRule) -> Option<&'static str> {
    text_index!(PROFILE_TEXT_JSON, "ihe_ro.json").get(&rule.id)
}

struct SectionIndex {
    dataset: Dataset<TableSection>,
    by_table: HashMap<String, usize>,
}

fn section_index() -> &'static SectionIndex {
    static INDEX: OnceLock<SectionIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<TableSection> = load(SECTIONS_JSON, "sections.json");
        let by_table = dataset
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.table.clone(), index))
            .collect();
        SectionIndex { dataset, by_table }
    })
}

/// The section of PS3.3 that holds each module, macro and IOD table, in the
/// order of the `modules` tables, then the `iods` tables.
pub fn sections() -> &'static [TableSection] {
    &section_index().dataset.rows
}

/// The section row of the PS3.3 table labelled `table`, such as `C.7-1`.
pub fn table_section(table: &str) -> Option<&'static TableSection> {
    let index = section_index();
    index.by_table.get(table).map(|&i| &index.dataset.rows[i])
}

/// Where something is in the Standard, as the app cites it in place of text
/// it does not bundle: the part, section and table, and the page on
/// dicom.nema.org, in the bundled edition, where the table is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Citation {
    /// The part, such as `PS3.3`.
    pub part: String,
    /// The section that holds the table, such as `C.7.1.1`; empty when the
    /// bundled data does not know it.
    pub section: String,
    /// The table's label, such as `C.7-1`.
    pub table: String,
    /// The table on dicom.nema.org, in the bundled edition.
    pub url: String,
}

impl Citation {
    /// *PS3.3 C.7.1.1, Table C.7-1*, or *PS3.3 Table C.7-1* without the
    /// section.
    pub fn text(&self) -> String {
        if self.section.is_empty() {
            format!("{} Table {}", self.part, self.table)
        } else {
            format!("{} {}, Table {}", self.part, self.section, self.table)
        }
    }
}

impl std::fmt::Display for Citation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

/// The citation of the PS3.3 table labelled `table`, such as `C.7-1`: its
/// section, and the table on the bundled edition's PS3.3 page.
pub fn table_citation(table: &str) -> Citation {
    let row = table_section(table);
    let anchor = row.map_or_else(|| format!("table_{table}"), |row| row.xml_id.clone());
    Citation {
        part: "PS3.3".to_owned(),
        section: row.map(|row| row.section.clone()).unwrap_or_default(),
        table: table.to_owned(),
        url: format!("{}output/html/part03.html#{anchor}", pin().base_url()),
    }
}

/// Where the Standard defines the attribute row `row`: the table that
/// defines it, wherever that table is included, and its section.
pub fn citation_of(row: &ModuleAttribute) -> Citation {
    table_citation(&row.table)
}

struct ContextGroupIndex {
    dataset: Dataset<ContextGroupCode>,
    by_cid: HashMap<String, Vec<usize>>,
}

fn context_group_index() -> &'static ContextGroupIndex {
    static INDEX: OnceLock<ContextGroupIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<ContextGroupCode> = load(CONTEXT_GROUPS_JSON, "context_groups.json");
        let mut by_cid: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, row) in dataset.rows.iter().enumerate() {
            by_cid.entry(row.cid.clone()).or_default().push(index);
        }
        ContextGroupIndex { dataset, by_cid }
    })
}

/// Every row of every bundled context group, group by group in the order of
/// their numbers: codes, includes of other groups, and one `unlisted` row
/// for each group that lists no codes.
pub fn context_groups() -> &'static [ContextGroupCode] {
    &context_group_index().dataset.rows
}

/// The rows of the context group `cid`, such as `9583`, in the order of its
/// table, includes unexpanded. Empty for a group that is not bundled.
pub fn context_group(cid: &str) -> Vec<&'static ContextGroupCode> {
    let index = context_group_index();
    index
        .by_cid
        .get(cid)
        .map(|rows| rows.iter().map(|&i| &index.dataset.rows[i]).collect())
        .unwrap_or_default()
}

/// The coded values of the context group `cid`, with the groups it includes
/// expanded in place, each group once. Empty for a group that is not bundled
/// or lists no codes.
pub fn context_group_codes(cid: &str) -> Vec<&'static ContextGroupCode> {
    fn expand(
        cid: &str,
        seen: &mut std::collections::HashSet<String>,
        out: &mut Vec<&'static ContextGroupCode>,
    ) {
        if !seen.insert(cid.to_owned()) {
            return;
        }
        for row in context_group(cid) {
            match row.kind {
                ContextGroupRowKind::Code => out.push(row),
                ContextGroupRowKind::Include => expand(&row.include, seen, out),
                ContextGroupRowKind::Unlisted => {}
            }
        }
    }
    let mut out = Vec::new();
    expand(cid, &mut std::collections::HashSet::new(), &mut out);
    out
}

struct Worklist {
    dataset: Dataset<WorklistRow>,
    by_iod: HashMap<String, Vec<usize>>,
}

fn worklist_index() -> &'static Worklist {
    static INDEX: OnceLock<Worklist> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<WorklistRow> = load(WORKLIST_JSON, "worklist_1c2c.json");
        let mut by_iod: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, row) in dataset.rows.iter().enumerate() {
            by_iod.entry(row.iod.clone()).or_default().push(index);
        }
        Worklist { dataset, by_iod }
    })
}

/// Every 1C and 2C attribute of the IODs of [`schema::CONDITION_IODS`], at
/// each place it can be in an instance, IOD by IOD.
pub fn worklist() -> &'static [WorklistRow] {
    &worklist_index().dataset.rows
}

/// The worklist rows of the IOD whose module table is labelled `iod_table`,
/// such as `A.20.3-1` for RT Plan. Empty for an IOD outside the worklist.
pub fn worklist_for(iod_table: &str) -> Vec<&'static WorklistRow> {
    let index = worklist_index();
    index
        .by_iod
        .get(iod_table)
        .map(|rows| rows.iter().map(|&i| &index.dataset.rows[i]).collect())
        .unwrap_or_default()
}

struct ConditionRules {
    dataset: Dataset<ConditionRule>,
    by_xml_id: HashMap<String, usize>,
}

fn condition_index() -> &'static ConditionRules {
    static INDEX: OnceLock<ConditionRules> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<ConditionRule> = serde_json::from_str(CONDITIONS_JSON)
            .unwrap_or_else(|e| panic!("rules/conditions.json does not load: {e}"));
        let by_xml_id = dataset
            .rows
            .iter()
            .enumerate()
            .map(|(index, rule)| (rule.source.xml_id.clone(), index))
            .collect();
        ConditionRules { dataset, by_xml_id }
    })
}

/// Every hand-coded condition rule, coded or not checkable, one per 1C or
/// 2C attribute row of a module or macro table.
pub fn condition_rules() -> &'static [ConditionRule] {
    &condition_index().dataset.rows
}

/// The condition rule of the attribute row whose `modules` row has the
/// `xml:id` `xml_id`, as a [`WorklistRow`] gives it. Every row of the
/// [`worklist`] has one, coded or not checkable; `None` for an attribute
/// row outside it, whose condition's text then stays unchecked.
pub fn condition_rule(xml_id: &str) -> Option<&'static ConditionRule> {
    let index = condition_index();
    index.by_xml_id.get(xml_id).map(|&i| &index.dataset.rows[i])
}

struct ReferenceMap {
    dataset: Dataset<Reference>,
    by_iod: HashMap<String, Vec<usize>>,
}

fn reference_index() -> &'static ReferenceMap {
    static INDEX: OnceLock<ReferenceMap> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<Reference> = serde_json::from_str(REFERENCES_JSON)
            .unwrap_or_else(|e| panic!("rules/references.json does not load: {e}"));
        let mut by_iod: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, row) in dataset.rows.iter().enumerate() {
            by_iod.entry(row.iod.clone()).or_default().push(index);
        }
        ReferenceMap { dataset, by_iod }
    })
}

/// Every place in the IODs of [`schema::REFERENCE_IODS`] where an attribute
/// holds the UID of another SOP Instance, Series, Study or Frame of
/// Reference, IOD by IOD.
pub fn references() -> &'static [Reference] {
    &reference_index().dataset.rows
}

/// The references of the IOD whose module table is labelled `iod_table`,
/// such as `A.20.3-1` for RT Plan. Empty for an IOD outside the map.
pub fn references_for(iod_table: &str) -> Vec<&'static Reference> {
    let index = reference_index();
    index
        .by_iod
        .get(iod_table)
        .map(|rows| rows.iter().map(|&i| &index.dataset.rows[i]).collect())
        .unwrap_or_default()
}

/// The attribute rows that name a UID like a reference but are left out of
/// the map, each with the reason.
pub fn reference_exclusions() -> &'static [ReferenceExclusion] {
    static EXCLUSIONS: OnceLock<Dataset<ReferenceExclusion>> = OnceLock::new();
    &EXCLUSIONS
        .get_or_init(|| {
            serde_json::from_str(REFERENCE_EXCLUSIONS_JSON)
                .unwrap_or_else(|e| panic!("rules/reference_exclusions.json does not load: {e}"))
        })
        .rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use schema::Row;

    fn elements_dataset() -> Dataset<Element> {
        serde_json::from_str(ELEMENTS_JSON).unwrap()
    }

    fn uids_dataset() -> Dataset<Uid> {
        serde_json::from_str(UIDS_JSON).unwrap()
    }

    #[test]
    fn the_pin_records_the_edition_and_a_checksum_of_each_part() {
        let pin = pin();
        assert_eq!(pin.edition, EDITION);
        assert_eq!(pin.violations(), Vec::<String>::new());
        let parts: Vec<(&str, &str)> = pin
            .parts
            .iter()
            .map(|p| (p.part.as_str(), p.path.as_str()))
            .collect();
        assert_eq!(
            parts,
            [
                ("PS3.3", "part03/part03.xml"),
                ("PS3.4", "part04/part04.xml"),
                ("PS3.5", "part05/part05.xml"),
                ("PS3.6", "part06/part06.xml"),
                ("PS3.15", "part15/part15.xml"),
                ("PS3.16", "part16/part16.xml"),
            ]
        );
    }

    #[test]
    fn the_elements_dataset_follows_its_schema() {
        let dataset = elements_dataset();
        assert_eq!(dataset.dataset, "elements");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.6");
        assert_eq!(dataset.tables, schema::ELEMENT_TABLES);
        assert_eq!(dataset.violations(), Vec::<String>::new());
    }

    #[test]
    fn the_uids_dataset_follows_its_schema() {
        let dataset = uids_dataset();
        assert_eq!(dataset.dataset, "uids");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.6");
        assert_eq!(dataset.tables, [schema::UID_TABLE]);
        assert_eq!(dataset.violations(), Vec::<String>::new());
    }

    #[test]
    fn every_element_row_of_each_table_is_present() {
        // The row counts of PS3.6 2026c Tables 6-1, 7-1, 8-1 and 9-1.
        let count = |table: &str| elements().iter().filter(|e| e.table == table).count();
        assert_eq!(count("6-1"), 5267);
        assert_eq!(count("7-1"), 22);
        assert_eq!(count("8-1"), 19);
        assert_eq!(count("9-1"), 1);
        assert_eq!(elements().len(), 5309);
    }

    #[test]
    fn every_uid_row_is_present() {
        // The row count of PS3.6 2026c Table A-1, and its two main kinds.
        assert_eq!(uids().len(), 468);
        let count = |kind| uids().iter().filter(|u| u.kind == kind).count();
        assert_eq!(count(UidKind::SopClass), 314);
        assert_eq!(count(UidKind::TransferSyntax), 63);
    }

    #[test]
    fn gantry_angle_is_ds_with_vm_1() {
        let gantry = element(0x300A_011E).unwrap();
        assert_eq!(gantry.keyword, "GantryAngle");
        assert_eq!(gantry.name, "Gantry Angle");
        assert_eq!(gantry.vr, ["DS"]);
        assert_eq!(gantry.vm, "1");
        assert!(!gantry.retired);
        assert_eq!(gantry.edition, "2026c");
        assert_eq!(gantry.table, "6-1");
        assert!(gantry.xml_id.starts_with("para_"));
    }

    #[test]
    fn known_elements_are_spot_checked() {
        let check = |tag: u32, keyword: &str, vr: &[&str], vm: &str, retired: bool| {
            let e = element(tag).unwrap_or_else(|| panic!("{tag:08X} is missing"));
            assert_eq!(
                (
                    e.keyword.as_str(),
                    e.vr.as_slice(),
                    e.vm.as_str(),
                    e.retired
                ),
                (
                    keyword,
                    vr.iter()
                        .map(|s| s.to_string())
                        .collect::<Vec<_>>()
                        .as_slice(),
                    vm,
                    retired
                ),
                "{tag:08X}"
            );
        };
        check(0x0002_0010, "TransferSyntaxUID", &["UI"], "1", false);
        check(0x0004_1220, "DirectoryRecordSequence", &["SQ"], "1", false);
        check(0x0008_0005, "SpecificCharacterSet", &["CS"], "1-n", false);
        check(0x0008_0001, "LengthToEnd", &["UL"], "1", true);
        check(0x0008_0080, "InstitutionName", &["LO"], "1", false);
        check(0x0010_0010, "PatientName", &["PN"], "1", false);
        check(
            0x0028_0106,
            "SmallestImagePixelValue",
            &["US", "SS"],
            "1",
            false,
        );
        check(
            0x0028_1200,
            "GrayLookupTableData",
            &["US", "SS", "OW"],
            "1-n or 1",
            true,
        );
        check(0x300A_00B0, "BeamSequence", &["SQ"], "1", false);
        check(0x3006_0050, "ContourData", &["DS"], "3-3n", false);
        check(0x7FE0_0010, "PixelData", &["OB", "OW"], "1", false);
        check(0xFFFE_E000, "Item", &[], "1", false);
    }

    #[test]
    fn the_dynamic_rtp_payload_element_is_present() {
        // PS3.6 Table 9-1 holds this one element.
        let current = element(0x0006_0001).unwrap();
        assert_eq!(current.keyword, "CurrentFrameFunctionalGroupsSequence");
        assert_eq!(current.name, "Current Frame Functional Groups Sequence");
        assert_eq!(current.vr, ["SQ"]);
        assert_eq!(current.vm, "1");
        assert!(!current.retired);
        assert_eq!(current.table, "9-1");
    }

    #[test]
    fn dicos_and_diconde_rows_keep_their_note() {
        assert!(elements().iter().any(|e| e.note == "DICOS" && !e.retired));
        assert!(elements().iter().any(|e| e.note == "DICONDE" && !e.retired));
    }

    #[test]
    fn repeating_group_tags_find_their_row() {
        let overlay = element(0x6002_3000).unwrap();
        assert_eq!(overlay.tag, "(60xx,3000)");
        assert_eq!(overlay.keyword, "OverlayData");
        assert_eq!(element(0x601E_0010).unwrap().keyword, "OverlayRows");
        assert_eq!(element(0x0020_3105).unwrap().tag, "(0020,31xx)");
    }

    #[test]
    fn private_tags_have_no_entry() {
        // (6001,3000) would match (60xx,3000) if odd groups were allowed.
        assert_eq!(element(0x6001_3000), None);
        assert_eq!(element(0x0019_0010), None);
        assert_eq!(element(0x0009_1001), None);
    }

    #[test]
    fn an_unknown_standard_tag_has_no_entry() {
        assert_eq!(element(0x0008_0003), None);
    }

    #[test]
    fn elements_are_found_by_keyword() {
        let institution = element_by_keyword("InstitutionName").unwrap();
        assert_eq!(institution.tag, "(0008,0080)");
        assert_eq!(institution.vr, ["LO"]);
        assert_eq!(
            element_by_keyword("GantryAngle").unwrap().tag,
            "(300A,011E)"
        );
        assert_eq!(element_by_keyword("gantryangle"), None);
        assert_eq!(element_by_keyword(""), None);
    }

    #[test]
    fn every_keyword_names_one_element() {
        let mut seen = std::collections::HashSet::new();
        for e in elements().iter().filter(|e| !e.keyword.is_empty()) {
            assert!(seen.insert(&e.keyword), "{} is repeated", e.keyword);
            assert_eq!(element_by_keyword(&e.keyword).unwrap().tag, e.tag);
        }
    }

    #[test]
    fn every_exact_tag_finds_its_own_row() {
        for e in elements() {
            let pattern = e.tag_pattern().unwrap();
            if pattern.is_exact() {
                assert_eq!(element(pattern.value).unwrap().tag, e.tag);
            }
        }
    }

    #[test]
    fn known_uids_are_spot_checked() {
        let plan = uid("1.2.840.10008.5.1.4.1.1.481.5").unwrap();
        assert_eq!(plan.name, "RT Plan Storage");
        assert_eq!(plan.keyword, "RTPlanStorage");
        assert_eq!(plan.kind, UidKind::SopClass);

        let explicit = uid("1.2.840.10008.1.2.1").unwrap();
        assert_eq!(explicit.name, "Explicit VR Little Endian");
        assert_eq!(explicit.kind, UidKind::TransferSyntax);

        let unified = uid("1.2.840.10008.1.2.4.70").unwrap();
        assert_eq!(unified.kind, UidKind::TransferSyntax);

        let dicom_scheme = uid("1.2.840.10008.2.16.4").unwrap();
        assert_eq!(dicom_scheme.kind, UidKind::Other);

        let retired = uid("1.2.840.10008.3.1.2.1.1").unwrap();
        assert!(retired.retired);
        assert!(retired.name.ends_with("(Retired)"));
    }

    #[test]
    fn a_padded_uid_is_found() {
        assert_eq!(
            uid("1.2.840.10008.1.2\0").unwrap().keyword,
            "ImplicitVRLittleEndian"
        );
        assert_eq!(
            uid("1.2.840.10008.1.2 ").unwrap().keyword,
            "ImplicitVRLittleEndian"
        );
        assert_eq!(uid("1.2.840.10008.9.9.9.9"), None);
    }

    fn iods_dataset() -> Dataset<Iod> {
        serde_json::from_str(IODS_JSON).unwrap()
    }

    fn modules_file() -> Dataset<ModuleAttribute> {
        serde_json::from_str(MODULES_JSON).unwrap()
    }

    fn sop_classes_dataset() -> Dataset<SopClass> {
        serde_json::from_str(SOP_CLASSES_JSON).unwrap()
    }

    fn values_dataset() -> Dataset<AttributeValue> {
        serde_json::from_str(VALUES_JSON).unwrap()
    }

    /// The RT Plan IOD's module table.
    const RT_PLAN: &str = "A.20.3-1";
    /// The RT Beams Module's table.
    const RT_BEAMS: &str = "C.8-50";

    #[test]
    fn the_iods_dataset_follows_its_schema() {
        let dataset = iods_dataset();
        assert_eq!(dataset.dataset, "iods");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
    }

    #[test]
    fn the_modules_dataset_follows_its_schema() {
        let dataset = modules_file();
        assert_eq!(dataset.dataset, "modules");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
    }

    #[test]
    fn the_sop_classes_dataset_follows_its_schema() {
        let dataset = sop_classes_dataset();
        assert_eq!(dataset.dataset, "sop_classes");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.4");
        assert_eq!(dataset.tables, [schema::SOP_CLASS_TABLE]);
        assert_eq!(dataset.violations(), Vec::<String>::new());
    }

    #[test]
    fn the_values_dataset_follows_its_schema() {
        let dataset = values_dataset();
        assert_eq!(dataset.dataset, "values");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
    }

    #[test]
    fn every_iod_row_is_present() {
        // The rows of the PS3.3 2026c Annex A IOD module tables and
        // functional group macro tables.
        let dataset = iods_dataset();
        assert_eq!(dataset.tables.len(), 206);
        assert_eq!(iods().len(), 3794);
        let count = |kind| iods().iter().filter(|r| r.kind == kind).count();
        assert_eq!(count(IodRowKind::Module), 3348);
        assert_eq!(count(IodRowKind::FunctionalGroup), 446);
        let distinct: std::collections::HashSet<&str> =
            iods().iter().map(|r| r.iod.as_str()).collect();
        assert_eq!(distinct.len(), 174);
    }

    #[test]
    fn every_module_row_is_present() {
        // The rows of every PS3.3 2026c module and macro table the extractor
        // reaches: Annex C and every table included from it.
        assert_eq!(modules_file().tables.len(), 719);
        assert_eq!(modules().len(), 10053);
        let count = |kind| modules().iter().filter(|r| r.kind == kind).count();
        assert_eq!(count(ModuleRowKind::Attribute), 8553);
        assert_eq!(count(ModuleRowKind::Include), 1500);
    }

    #[test]
    fn every_value_row_is_present() {
        assert_eq!(values_dataset().tables.len(), 404);
        assert_eq!(values().len(), 4695);
        let count = |kind| values().iter().filter(|r| r.kind == kind).count();
        assert_eq!(count(ValueKind::Enumerated), 2491);
        assert_eq!(count(ValueKind::Defined), 2204);
    }

    #[test]
    fn every_sop_class_row_is_present() {
        // The rows of PS3.4 2026c Table B.5-1, and those whose IOD fixes a
        // modality.
        assert_eq!(sop_classes().len(), 173);
        let with_modality = sop_classes().iter().filter(|r| !r.modality.is_empty());
        assert_eq!(with_modality.count(), 94);
    }

    #[test]
    fn every_include_names_a_table_with_rows() {
        let tables = modules_file().tables;
        for row in modules()
            .iter()
            .filter(|r| r.kind == ModuleRowKind::Include)
        {
            assert!(tables.contains(&row.include), "{}", row.include);
            assert!(
                module_rows(&row.include).is_some_and(|rows| !rows.is_empty()),
                "{}",
                row.include
            );
        }
    }

    #[test]
    fn each_table_s_rows_are_together_in_the_order_of_its_tables() {
        let tables = modules_file().tables;
        let mut order = modules()
            .iter()
            .map(|r| tables.iter().position(|t| *t == r.table).unwrap());
        let mut last = order.next().unwrap();
        for next in order {
            assert!(next >= last);
            last = next;
        }
    }

    #[test]
    fn every_module_of_every_iod_is_in_modules_and_expands() {
        for row in iods() {
            assert!(
                module_rows(&row.module_table).is_some(),
                "{}",
                row.module_table
            );
            let expanded = expand_module(&row.module_table)
                .unwrap_or_else(|| panic!("{} does not expand", row.module_table));
            assert!(!expanded.is_empty(), "{}", row.module_table);
        }
    }

    #[test]
    fn every_sop_class_has_an_iod_and_is_a_sop_class_in_uids() {
        for class in sop_classes() {
            assert!(!iod_modules(&class.iod).is_empty(), "{}", class.uid);
            assert_eq!(
                uid(&class.uid).map(|u| u.kind),
                Some(UidKind::SopClass),
                "{}",
                class.uid
            );
        }
    }

    #[test]
    fn every_value_belongs_to_an_attribute_row() {
        let attributes: std::collections::HashSet<(&str, String)> = modules()
            .iter()
            .filter(|r| r.kind == ModuleRowKind::Attribute)
            .map(|r| (r.table.as_str(), r.full_path().join("/")))
            .collect();
        for value in values() {
            assert!(
                attributes.contains(&(value.table.as_str(), value.path.join("/"))),
                "{}",
                value.table
            );
        }
    }

    #[test]
    fn every_module_tag_is_in_the_dictionary_and_every_parent_is_a_sequence() {
        let find = |tag: &str| -> Option<&'static Element> {
            let pattern = TagPattern::parse(tag)?;
            if pattern.is_exact() {
                element(pattern.value)
            } else {
                elements().iter().find(|e| e.tag == tag)
            }
        };
        for row in modules() {
            if row.kind == ModuleRowKind::Attribute {
                assert!(find(&row.tag).is_some(), "{} {}", row.table, row.tag);
            }
            for parent in &row.path {
                let sequence = find(parent).is_some_and(|e| e.vr == ["SQ"]);
                assert!(sequence, "{} {parent}", row.table);
            }
        }
    }

    #[test]
    fn enhanced_mr_lists_its_functional_group_macros() {
        let enhanced_mr = iods()
            .iter()
            .find(|r| r.iod_name == "Enhanced MR Image")
            .unwrap();
        let groups: Vec<&Iod> = iod_modules(&enhanced_mr.iod)
            .into_iter()
            .filter(|r| r.kind == IodRowKind::FunctionalGroup)
            .collect();
        assert_eq!(groups.len(), 29);
        let pixel_measures = groups
            .iter()
            .find(|r| r.module == "Pixel Measures")
            .unwrap();
        assert_eq!(pixel_measures.ie, "");
        assert_ne!(pixel_measures.table, pixel_measures.iod);
    }

    #[test]
    fn gantry_angle_is_type_1c_in_the_control_point_sequence_of_rt_beams() {
        let gantry = module_rows(RT_BEAMS)
            .unwrap()
            .iter()
            .find(|r| r.tag == "(300A,011E)")
            .unwrap();
        assert_eq!(gantry.name, "Gantry Angle");
        assert_eq!(gantry.depth, 2);
        assert_eq!(gantry.path, ["(300A,00B0)", "(300A,0111)"]);
        assert_eq!(gantry.attribute_type, "1C");
        assert_eq!(gantry.edition, EDITION);
        assert!(gantry.xml_id.starts_with("para_"));

        let found = locate(RT_PLAN, &[0x300A_00B0, 0x300A_0111, 0x300A_011E]);
        assert_eq!(found.len(), 1);
        let (module, location) = &found[0];
        assert_eq!(module.module, "RT Beams");
        assert_eq!(module.module_table, RT_BEAMS);
        assert_eq!(location.row, *gantry);
        assert_eq!(location.depth(), 2);
        assert!(
            locate(RT_PLAN, &[0x300A_011E]).is_empty(),
            "not at the top level"
        );
    }

    #[test]
    fn rt_plan_has_rt_beams_with_usage_c_and_its_condition() {
        let beams = iod_modules(RT_PLAN)
            .into_iter()
            .find(|r| r.module == "RT Beams")
            .unwrap();
        assert_eq!(beams.iod_name, "RT Plan");
        assert_eq!(beams.ie, "Plan");
        assert_eq!(beams.module_table, RT_BEAMS);
        assert_eq!(beams.usage, "C");
        match iod_condition(beams) {
            Some(condition) => {
                assert!(has_text());
                assert!(condition.starts_with("Required if RT Fraction Scheme Module exists"));
            }
            None => assert!(!has_text()),
        }
    }

    #[test]
    fn rt_plan_storage_maps_to_the_rt_plan_iod_and_rtplan() {
        let plan = sop_class("1.2.840.10008.5.1.4.1.1.481.5").unwrap();
        assert_eq!(plan.name, "RT Plan Storage");
        assert_eq!(plan.iod, RT_PLAN);
        assert_eq!(plan.modality, "RTPLAN");
        let source = values()
            .iter()
            .find(|v| v.xml_id == plan.modality_xml_id)
            .unwrap();
        assert_eq!(source.value, "RTPLAN");
        assert_eq!(source.kind, ValueKind::Enumerated);
        assert_eq!(source.path, ["(0008,0060)"]);
        assert_eq!(sop_class("1.2.840.10008.5.1.4.1.1.481.5\0"), Some(plan));
        assert_eq!(
            sop_class("1.2.840.10008.1.1"),
            None,
            "Verification is not a Storage class"
        );
    }

    #[test]
    fn known_modalities_are_spot_checked() {
        let modality = |uid: &str| sop_class(uid).unwrap().modality.as_str();
        assert_eq!(modality("1.2.840.10008.5.1.4.1.1.481.2"), "RTDOSE");
        assert_eq!(modality("1.2.840.10008.5.1.4.1.1.481.3"), "RTSTRUCT");
        assert_eq!(modality("1.2.840.10008.5.1.4.1.1.2"), "CT");
        assert_eq!(modality("1.2.840.10008.5.1.4.1.1.4.1"), "MR");
        assert_eq!(
            modality("1.2.840.10008.5.1.4.1.1.7"),
            "",
            "Secondary Capture fixes none"
        );
    }

    #[test]
    fn beam_type_has_the_enumerated_values_static_and_dynamic() {
        let found = locate(RT_PLAN, &[0x300A_00B0, 0x300A_00C4]);
        assert_eq!(found.len(), 1);
        let values: Vec<(&str, ValueKind, u32)> = values_at(&found[0].1)
            .iter()
            .map(|v| (v.value.as_str(), v.kind, v.position))
            .collect();
        assert_eq!(
            values,
            [
                ("STATIC", ValueKind::Enumerated, 0),
                ("DYNAMIC", ValueKind::Enumerated, 0),
            ]
        );
    }

    #[test]
    fn patient_s_name_is_type_2_in_the_patient_module() {
        let patient = iod_modules(RT_PLAN)
            .into_iter()
            .find(|r| r.module == "Patient")
            .unwrap();
        let name = module_rows(&patient.module_table)
            .unwrap()
            .iter()
            .find(|r| r.tag == "(0010,0010)")
            .unwrap();
        assert_eq!(name.name, "Patient's Name");
        assert_eq!(name.depth, 0);
        assert_eq!(name.attribute_type, "2");
    }

    #[test]
    fn included_macros_are_expanded_under_their_sequence() {
        // The RT Beams Module includes the SOP Instance Reference Macro in
        // the Referenced Dose Sequence items of each control point, among
        // others.
        let expanded = expand_module(RT_BEAMS).unwrap();
        let reference = expanded
            .iter()
            .find(|l| {
                l.row.tag == "(0008,1155)"
                    && l.path == ["(300A,00B0)", "(300A,0111)", "(300C,0080)"]
            })
            .unwrap();
        assert_eq!(reference.row.table, "10-11");
        assert_eq!(reference.via, ["10-11"]);
        assert!(expanded.len() > module_rows(RT_BEAMS).unwrap().len());
    }

    #[test]
    fn functional_group_attributes_are_found_under_their_sequence() {
        let enhanced_mr = iods()
            .iter()
            .find(|r| r.iod_name == "Enhanced MR Image")
            .unwrap();
        // Pixel Spacing in the Pixel Measures Sequence of the shared groups.
        let found = locate(
            &enhanced_mr.iod,
            &[SHARED_FUNCTIONAL_GROUPS, 0x0028_9110, 0x0028_0030],
        );
        assert_eq!(found.len(), 1);
        let (group, location) = &found[0];
        assert_eq!(group.module, "Pixel Measures");
        assert_eq!(location.path, ["(5200,9229)", "(0028,9110)"]);
        assert!(locate(&enhanced_mr.iod, &[0x0028_9110, 0x0028_0030]).is_empty());
    }

    // @req-4.7 @unit: the attributes directly in one data set.
    #[test]
    fn the_attributes_of_the_top_level_are_found_with_their_module() {
        let found = attributes_at(RT_PLAN, &[]);
        let date = found
            .iter()
            .find(|(_, l)| l.row.tag == "(300A,0006)")
            .expect("RT Plan Date is at the top level");
        assert_eq!(date.0.module, "RT General Plan");
        assert_eq!(date.1.row.name, "RT Plan Date");
        assert_eq!(date.1.row.attribute_type, "2");
        assert!(found.iter().all(|(_, l)| l.depth() == 0));
        assert!(
            found.iter().all(|(m, _)| m.kind == IodRowKind::Module),
            "no functional group at the top level"
        );
        // Gantry Angle is not at the top level.
        assert!(found.iter().all(|(_, l)| l.row.tag != "(300A,011E)"));
    }

    // @req-4.7 @unit: the attributes of a control point item.
    #[test]
    fn the_attributes_of_a_control_point_item_are_found() {
        let found = attributes_at(RT_PLAN, &[0x300A_00B0, 0x300A_0111]);
        let of = |tag: &str| {
            found
                .iter()
                .find(|(_, l)| l.row.tag == tag)
                .map(|(m, l)| (m.module.as_str(), l.row.attribute_type.as_str()))
        };
        assert_eq!(of("(300A,0112)"), Some(("RT Beams", "1")));
        assert_eq!(of("(300A,011E)"), Some(("RT Beams", "1C")));
        assert_eq!(of("(300A,00C0)"), None, "Beam Number is one item up");
        assert!(
            found
                .iter()
                .all(|(_, l)| l.path == ["(300A,00B0)", "(300A,0111)"])
        );
    }

    #[test]
    fn functional_group_attributes_are_found_in_their_item() {
        let enhanced_mr = iods()
            .iter()
            .find(|r| r.iod_name == "Enhanced MR Image")
            .unwrap();
        let found = attributes_at(&enhanced_mr.iod, &[SHARED_FUNCTIONAL_GROUPS, 0x0028_9110]);
        let (group, location) = found
            .iter()
            .find(|(_, l)| l.row.tag == "(0028,0030)")
            .expect("Pixel Spacing");
        assert_eq!(group.module, "Pixel Measures");
        assert_eq!(location.path, ["(5200,9229)", "(0028,9110)"]);
        assert!(attributes_at(&enhanced_mr.iod, &[0x0028_9110]).is_empty());
    }

    #[test]
    fn an_unknown_iod_has_no_attributes() {
        assert!(attributes_at("A.999-1", &[]).is_empty());
        assert!(attributes_at("A.999-1", &[0x300A_00B0]).is_empty());
    }

    #[test]
    fn an_unknown_iod_or_table_finds_nothing() {
        assert!(iod_modules("A.999-1").is_empty());
        assert!(locate("A.999-1", &[0x0010_0010]).is_empty());
        assert_eq!(module_rows("C.999-1"), None);
        assert_eq!(expand_module("C.999-1"), None);
        assert!(locate(RT_PLAN, &[]).is_empty());
    }

    #[test]
    fn the_deid_dataset_follows_its_schema() {
        let dataset: Dataset<DeidRow> = serde_json::from_str(DEID_JSON).unwrap();
        assert_eq!(dataset.dataset, "deid");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.15");
        assert_eq!(dataset.tables, [schema::DEID_TABLE]);
        assert_eq!(dataset.violations(), Vec::<String>::new());
        for row in &dataset.rows {
            assert_eq!(row.edition, EDITION, "{}", row.tag);
            assert_eq!(row.table, "E.1-1", "{}", row.tag);
            assert!(row.xml_id.starts_with("para_"), "{}", row.tag);
        }
    }

    #[test]
    fn every_deid_row_is_present() {
        // The 656 body rows of PS3.15 2026c Table E.1-1; the extractor reads
        // every one, so this is also the table's row count.
        assert_eq!(deid().len(), 656);
        let private: Vec<&DeidRow> = deid()
            .iter()
            .filter(|r| r.tag == schema::DEID_PRIVATE_TAG)
            .collect();
        assert_eq!(private.len(), 1);
        assert_eq!(private[0].name, "Private Attributes");
        assert_eq!(private[0].option(DeidOption::RetainSafePrivate), "C");
    }

    #[test]
    fn known_deid_rows_are_spot_checked() {
        let check = |tag: u32, name: &str, basic: &str, option: Option<(DeidOption, &str)>| {
            let row = deid_row(tag).unwrap_or_else(|| panic!("{tag:08X} is missing"));
            assert_eq!(row.name, name, "{tag:08X}");
            assert_eq!(row.basic, basic, "{name}");
            for each in DeidOption::ALL {
                let expected = match option {
                    Some((o, code)) if o == each => code,
                    _ if each == DeidOption::RetainLongitudinalModifiedDates
                        && name == "Study Date" =>
                    {
                        "C"
                    }
                    _ => "",
                };
                assert_eq!(row.option(each), expected, "{name} {each:?}");
            }
        };
        check(0x0010_0010, "Patient's Name", "Z", None);
        check(
            0x0020_000D,
            "Study Instance UID",
            "U",
            Some((DeidOption::RetainUids, "K")),
        );
        check(
            0x0008_0020,
            "Study Date",
            "Z",
            Some((DeidOption::RetainLongitudinalFullDates, "K")),
        );
        // The story's acceptance criteria give X; 2026c writes X/Z/D.
        check(
            0x0018_1000,
            "Device Serial Number",
            "X/Z/D",
            Some((DeidOption::RetainDeviceIdentity, "K")),
        );
    }

    #[test]
    fn repeating_group_tags_find_their_deid_row() {
        assert_eq!(deid_row(0x6002_3000).unwrap().tag, "(60xx,3000)");
        assert_eq!(deid_row(0x601E_4000).unwrap().tag, "(60xx,4000)");
        assert_eq!(deid_row(0x5004_1234).unwrap().tag, "(50xx,xxxx)");
        // (6001,3000) would match (60xx,3000) if odd groups were allowed.
        assert_eq!(deid_row(0x6001_3000), None);
        assert_eq!(deid_row(0x0019_1001), None);
        // Gantry Angle is not in the table.
        assert_eq!(deid_row(0x300A_011E), None);
    }

    #[test]
    fn every_exact_deid_tag_finds_its_own_row() {
        for row in deid() {
            if let Some(pattern) = row.tag_pattern().filter(TagPattern::is_exact) {
                assert_eq!(deid_row(pattern.value), Some(row), "{}", row.tag);
            }
        }
    }

    #[test]
    fn the_vr_rules_follow_their_schema() {
        let dataset: Dataset<VrRule> = serde_json::from_str(VR_RULES_JSON).unwrap();
        assert_eq!(dataset.dataset, "vr");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.5");
        assert_eq!(dataset.tables, [schema::VR_TABLE]);
        assert_eq!(dataset.violations(), Vec::<String>::new());
        for rule in &dataset.rows {
            assert_eq!(rule.source.edition, EDITION, "{}", rule.vr);
        }
    }

    #[test]
    fn there_is_one_vr_rule_per_vr_of_table_6_2_1() {
        let mut found: Vec<&str> = vr::rules().iter().map(|r| r.vr.as_str()).collect();
        // The table lists FL before FD; VRS is in alphabetical order.
        assert_eq!(found[7..9], ["FL", "FD"]);
        found.sort_unstable();
        assert_eq!(found, schema::VRS);
    }

    #[test]
    fn the_charsets_follow_their_schema() {
        let dataset: Dataset<CharacterSetTerm> = serde_json::from_str(CHARSETS_JSON).unwrap();
        assert_eq!(dataset.dataset, "charsets");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.tables, schema::CHARSET_TABLES);
        assert_eq!(dataset.violations(), Vec::<String>::new());
        for term in &dataset.rows {
            assert_eq!(term.source.edition, EDITION, "{}", term.term);
        }
    }

    #[test]
    fn every_defined_term_has_a_codec() {
        // 13 terms in C.12-2 with the default repertoire, 13 in C.12-3, 4 in
        // C.12-4 and 3 in C.12-5.
        let count = |table: &str| charset::terms().iter().filter(|t| t.table == table).count();
        assert_eq!(schema::CHARSET_TABLES.map(count), [13, 13, 4, 3]);
        for term in charset::terms() {
            let set = SpecificCharacterSet::parse(&term.term).unwrap();
            assert_eq!(set.terms(), [term]);
            assert!(!term.designations.is_empty(), "{}", term.term);
        }
    }

    fn context_groups_dataset() -> Dataset<ContextGroupCode> {
        serde_json::from_str(CONTEXT_GROUPS_JSON).unwrap()
    }

    /// The tables the RT IODs' modules reach, includes followed.
    fn rt_tables() -> std::collections::BTreeSet<&'static str> {
        let mut queue: Vec<&str> = iods()
            .iter()
            .filter(|r| schema::RT_IODS.contains(&r.iod_name.as_str()))
            .map(|r| r.module_table.as_str())
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(table) = queue.pop() {
            if seen.insert(table) {
                for row in module_rows(table).unwrap() {
                    if row.kind == ModuleRowKind::Include {
                        queue.push(&row.include);
                    }
                }
            }
        }
        seen
    }

    #[test]
    fn the_context_groups_dataset_follows_its_schema() {
        let dataset = context_groups_dataset();
        assert_eq!(dataset.dataset, "context_groups");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.16");
        assert_eq!(dataset.violations(), Vec::<String>::new());
        for row in &dataset.rows {
            assert_eq!(row.table, format!("CID {}", row.cid), "{}", row.cid);
        }
    }

    #[test]
    fn every_context_group_row_is_present() {
        // The rows of the 108 PS3.16 2026c context groups that the RT IODs'
        // modules reference, directly (62, one of them, CID 9545, named
        // without a link) or through includes.
        assert_eq!(context_groups_dataset().tables.len(), 108);
        assert_eq!(context_groups().len(), 4046);
        let count = |kind| context_groups().iter().filter(|r| r.kind == kind).count();
        assert_eq!(count(ContextGroupRowKind::Code), 3987);
        assert_eq!(count(ContextGroupRowKind::Include), 49);
        assert_eq!(count(ContextGroupRowKind::Unlisted), 10);
        let repeated = context_groups().iter().filter(|r| r.occurrence > 1);
        assert_eq!(repeated.count(), 9, "codes a group lists twice");
    }

    #[test]
    fn every_included_group_is_in_the_dataset() {
        for row in context_groups() {
            if row.kind == ContextGroupRowKind::Include {
                assert!(!context_group(&row.include).is_empty(), "{}", row.key());
            }
        }
    }

    /// Every `CID n` a text names, in order.
    fn cids_named(text: &str) -> Vec<&str> {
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
                (end > 0).then(|| &rest[..end])
            })
            .collect()
    }

    #[test]
    fn cids_are_found_in_text() {
        assert_eq!(
            cids_named("Defined CID 7458, or CID 9583. CIDx 1, ACID 2, CID 3a"),
            ["7458", "9583", "3"]
        );
    }

    /// Every CID a cell of an RT module row references is bundled: `cid`,
    /// which is the first one (or an include's Baseline CID), and, with the
    /// `standard-text` feature, every `CID n` of the row's description, which
    /// is where a row naming several groups names the rest.
    #[test]
    fn every_rt_module_cid_is_in_context_groups() {
        let tables = rt_tables();
        assert!(tables.contains(RT_BEAMS));
        let mut checked = std::collections::HashSet::new();
        let mut beyond_first = 0;
        for table in tables {
            for row in module_rows(table).unwrap() {
                let mut cids: Vec<&str> = Vec::new();
                if !row.cid.is_empty() {
                    cids.push(&row.cid);
                }
                if let Some(description) = description_of(row) {
                    for paragraph in &description.paragraphs {
                        for cid in cids_named(paragraph) {
                            if cid != row.cid {
                                beyond_first += 1;
                            }
                            cids.push(cid);
                        }
                    }
                }
                for cid in cids {
                    assert!(!context_group(cid).is_empty(), "{} CID {cid}", row.key());
                    checked.insert(cid.to_owned());
                }
            }
        }
        assert!(!checked.is_empty());
        if has_text() {
            assert!(
                beyond_first > 0,
                "a description names a CID after the first"
            );
        }
    }

    /// PS3.16 2026c gives no `Type:` for four groups that list no codes;
    /// that is kept as "not stated", apart from Non-Extensible groups.
    #[test]
    fn a_group_without_a_type_is_not_read_as_non_extensible() {
        let unstated: Vec<&str> = context_groups()
            .iter()
            .filter(|r| r.extensible.is_none())
            .map(|r| r.cid.as_str())
            .collect();
        assert_eq!(unstated, ["82", "5001", "5002", "7007"]);
        assert!(
            context_groups()
                .iter()
                .filter(|r| r.extensible.is_none())
                .all(|r| r.kind == ContextGroupRowKind::Unlisted)
        );
        assert!(context_groups().iter().any(|r| r.extensible == Some(false)));
    }

    #[test]
    fn a_group_outside_the_rt_modules_is_not_bundled() {
        // CID 4021, PET radiopharmaceuticals, is used by the PET modules only.
        assert!(context_group("4021").is_empty());
        assert!(context_group_codes("4021").is_empty());
    }

    #[test]
    fn rt_plan_radiotherapy_procedure_technique_has_its_eight_codes() {
        // The RT Beams Module names CID 9583. In PS3.16 2026c it is
        // Extensible, and includes CID 9511 (6 codes) and CID 9512 (2).
        assert!(
            module_rows(RT_BEAMS)
                .unwrap()
                .iter()
                .any(|r| r.cid == "9583")
        );
        let own = context_group("9583");
        assert_eq!(own.len(), 2);
        assert!(own.iter().all(|r| r.kind == ContextGroupRowKind::Include));
        assert_eq!(own[0].extensible, Some(true));
        assert_eq!(own[0].group, "RT Plan Radiotherapy Procedure Technique");
        let codes = context_group_codes("9583");
        assert_eq!(codes.len(), 8);
        assert_eq!(
            codes.iter().filter(|c| c.cid == "9511").count(),
            6,
            "{codes:?}"
        );
        assert_eq!(codes.iter().filter(|c| c.cid == "9512").count(), 2);
        assert!(codes.iter().all(|c| c.kind == ContextGroupRowKind::Code));
        assert!(
            codes
                .iter()
                .any(|c| (c.scheme.as_str(), c.value.as_str()) == ("DCM", "130102"))
        );
        for code in &codes {
            assert_eq!(code.edition, EDITION);
            assert!(code.xml_id.starts_with("para_"), "{}", code.key());
        }
    }

    #[test]
    fn a_group_that_lists_no_codes_is_found_but_expands_to_nothing() {
        let ucum = context_group("82");
        assert_eq!(ucum.len(), 1);
        assert_eq!(ucum[0].kind, ContextGroupRowKind::Unlisted);
        assert_eq!(ucum[0].group, "Measurement Unit");
        assert!(context_group_codes("82").is_empty());
    }

    #[test]
    fn including_groups_are_expanded_once_each() {
        for cid in context_groups().iter().map(|r| r.cid.as_str()) {
            let codes = context_group_codes(cid);
            let mut keys: Vec<String> = codes.iter().map(|c| schema::Row::key(*c)).collect();
            let all = keys.len();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), all, "CID {cid}");
        }
    }

    #[cfg(feature = "standard-text")]
    #[test]
    fn the_descriptions_dataset_follows_its_schema() {
        let dataset: Dataset<Description> = serde_json::from_str(DESCRIPTIONS_JSON).unwrap();
        assert_eq!(dataset.dataset, "descriptions");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.tables, modules_file().tables);
        assert_eq!(dataset.violations(), Vec::<String>::new());
        assert!(has_text());
    }

    #[cfg(feature = "standard-text")]
    #[test]
    fn every_module_attribute_row_finds_its_description() {
        let attributes: Vec<String> = modules()
            .iter()
            .filter(|r| r.kind == ModuleRowKind::Attribute)
            .map(schema::Row::key)
            .collect();
        let found: Vec<String> = descriptions().iter().map(schema::Row::key).collect();
        assert_eq!(found, attributes);
        for row in modules() {
            let description = description_of(row);
            assert_eq!(
                description.is_some(),
                row.kind == ModuleRowKind::Attribute,
                "{}",
                schema::Row::key(row)
            );
        }
        // Every attribute row of PS3.3 2026c has some text.
        assert!(descriptions().iter().all(|d| !d.paragraphs.is_empty()));
    }

    #[cfg(feature = "standard-text")]
    #[test]
    fn gantry_angle_has_a_description_from_ps3_3() {
        let gantry = description("C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)").unwrap();
        assert_eq!(gantry.edition, EDITION);
        assert_eq!(gantry.table, RT_BEAMS);
        assert!(schema::is_xml_id(&gantry.xml_id));
        assert!(gantry.xml_id.starts_with("para_"));
        let first = gantry.paragraphs.first().map(String::as_str).unwrap();
        assert!(
            first.starts_with("Gantry angle of radiation source"),
            "{first}"
        );
        assert!(
            first.contains("Required for first Item of Control Point Sequence (300A,0111)"),
            "{first}"
        );
        assert_eq!(
            gantry.paragraphs.last().map(String::as_str),
            Some("See Section C.8.8.14.13.")
        );
        let found = locate(RT_PLAN, &[0x300A_00B0, 0x300A_0111, 0x300A_011E]);
        assert_eq!(description_of(found[0].1.row), Some(gantry));
    }

    #[cfg(feature = "standard-text")]
    #[test]
    fn a_description_keeps_value_lists_and_notes() {
        let beam_type = description("C.8-50|(300A,00B0)/(300A,00C4)").unwrap();
        assert_eq!(
            beam_type.paragraphs[0],
            "Motion characteristic of Beam. See Note 5."
        );
        assert_eq!(beam_type.paragraphs[1], "Enumerated Values:");
        assert!(beam_type.paragraphs[2].starts_with("STATIC: "));
        assert!(beam_type.paragraphs[3].starts_with("DYNAMIC: "));
    }

    fn worklist_dataset() -> Dataset<WorklistRow> {
        serde_json::from_str(WORKLIST_JSON).unwrap()
    }

    #[test]
    fn the_worklist_follows_its_schema() {
        let dataset = worklist_dataset();
        assert_eq!(dataset.dataset, "worklist_1c2c");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
        let names: std::collections::BTreeSet<&str> =
            worklist().iter().map(|r| r.iod_name.as_str()).collect();
        assert_eq!(
            names,
            schema::CONDITION_IODS.into_iter().collect(),
            "every scoped IOD, and only those"
        );
    }

    #[test]
    fn the_worklist_has_its_counts() {
        // The 1C and 2C rows of PS3.3 2026c, per IOD, as in data/README.md.
        let count = |name: &str| worklist().iter().filter(|r| r.iod_name == name).count();
        assert_eq!(count("RT Plan"), 2112);
        assert_eq!(count("RT Structure Set"), 2043);
        assert_eq!(count("RT Dose"), 2139);
        assert_eq!(count("CT Image"), 3330);
        assert_eq!(count("MR Image"), 2676);
        assert_eq!(count("Enhanced MR Image"), 3039);
        assert_eq!(count("Positron Emission Tomography Image"), 2842);
        assert_eq!(count("Nuclear Medicine Image"), 2702);
        assert_eq!(worklist().len(), 20883);
        assert_eq!(worklist_for(RT_PLAN).len(), 2112);
        assert!(worklist_for("A.999-1").is_empty());
        let distinct: std::collections::HashSet<&str> = worklist_for(RT_PLAN)
            .iter()
            .map(|r| r.xml_id.as_str())
            .collect();
        assert_eq!(distinct.len(), 189, "attribute rows of RT Plan");
    }

    #[test]
    fn gantry_angle_is_in_the_rt_plan_worklist() {
        let key = "A.20.3-1|C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)";
        let gantry = worklist_for(RT_PLAN)
            .into_iter()
            .find(|r| schema::Row::key(*r) == key)
            .unwrap();
        assert_eq!(gantry.iod_name, "RT Plan");
        assert_eq!(gantry.kind, IodRowKind::Module);
        assert_eq!(gantry.attribute_type, "1C");
        assert_eq!(gantry.table, RT_BEAMS);
        assert_eq!(gantry.edition, EDITION);
        match worklist_condition(gantry) {
            Some(condition) => assert!(
                condition
                    .join(" ")
                    .contains("Required for first Item of Control Point Sequence (300A,0111)")
            ),
            None => assert!(!has_text()),
        }
        let row = module_rows(RT_BEAMS)
            .unwrap()
            .iter()
            .find(|r| r.tag == "(300A,011E)")
            .unwrap();
        assert_eq!(gantry.xml_id, row.xml_id);
    }

    #[test]
    fn every_worklist_row_is_a_1c_or_2c_row_of_modules() {
        let rows: HashMap<&str, &ModuleAttribute> = modules()
            .iter()
            .filter(|r| r.kind == ModuleRowKind::Attribute)
            .map(|r| (r.xml_id.as_str(), r))
            .collect();
        for row in worklist() {
            let key = row.key();
            let source = rows
                .get(row.xml_id.as_str())
                .unwrap_or_else(|| panic!("{key}"));
            assert_eq!(source.table, row.table, "{key}");
            assert_eq!(source.attribute_type, row.attribute_type, "{key}");
            assert_eq!(source.occurrence, row.occurrence, "{key}");
            let own: Vec<String> = source.full_path().into_iter().map(str::to_owned).collect();
            assert!(row.path.ends_with(&own), "{key}");
            assert!(
                iod_modules(&row.iod)
                    .iter()
                    .any(|m| m.module_table == row.module && m.kind == row.kind),
                "{key}"
            );
        }
    }

    fn conditions_dataset() -> Dataset<ConditionRule> {
        serde_json::from_str(CONDITIONS_JSON).unwrap()
    }

    #[test]
    fn the_condition_rules_follow_their_schema() {
        let dataset = conditions_dataset();
        assert_eq!(dataset.dataset, "conditions");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
        let mut ids = std::collections::HashSet::new();
        for rule in condition_rules() {
            assert!(ids.insert(rule.id.as_str()), "{} is repeated", rule.id);
            assert_eq!(condition_rule(&rule.source.xml_id), Some(rule));
        }
        // Every table the file lists is cited.
        for table in &dataset.tables {
            assert!(dataset.rows.iter().any(|r| &r.table == table), "{table}");
        }
        assert_eq!(condition_rule("para_missing"), None);
    }

    /// How many items deep, from the top-level data set, `row`'s attribute
    /// is in an instance. A functional group row's `path` starts inside the
    /// functional group item, which is itself an item of the Shared or
    /// Per-Frame Functional Groups Sequence, so it is one item deeper.
    pub(crate) fn item_depth(row: &WorklistRow) -> usize {
        row.path.len() - 1 + usize::from(row.kind == IodRowKind::FunctionalGroup)
    }

    #[test]
    fn a_functional_group_row_is_one_item_deeper_than_its_path() {
        let enhanced_mr = |key: &str| {
            worklist_for("A.36-1")
                .into_iter()
                .find(|r| schema::Row::key(*r) == key)
                .unwrap_or_else(|| panic!("{key}"))
        };
        let pixel_spacing = enhanced_mr("A.36-1|C.7.6.16-2|(0028,9110)/(0028,0030)");
        assert_eq!(pixel_spacing.kind, IodRowKind::FunctionalGroup);
        assert_eq!(item_depth(pixel_spacing), 2);
        let planar = enhanced_mr("A.36-1|C.8-79|(0028,0006)");
        assert_eq!(planar.kind, IodRowKind::Module);
        assert_eq!(item_depth(planar), 0);
    }

    #[test]
    fn every_worklist_row_of_every_scoped_iod_has_a_rule() {
        // The keys of the rows without a rule, one per attribute row, by IOD.
        let mut missing: std::collections::BTreeMap<
            &str,
            std::collections::BTreeMap<&str, String>,
        > = schema::CONDITION_IODS
            .into_iter()
            .map(|name| (name, std::collections::BTreeMap::new()))
            .collect();
        for row in worklist() {
            if condition_rule(&row.xml_id).is_none() {
                missing
                    .get_mut(row.iod_name.as_str())
                    .unwrap_or_else(|| panic!("{}: not a scoped IOD", row.iod_name))
                    .entry(row.xml_id.as_str())
                    .or_insert_with(|| row.key());
            }
        }
        for (iod, rows) in &missing {
            let keys: Vec<&String> = rows.values().collect();
            assert!(keys.is_empty(), "{iod}: rows without a rule: {keys:#?}");
        }
        // One rule per attribute row: with every_rule_cites_a_worklist_row
        // and the dataset's unique xml:ids, no rule is left over.
        let distinct: std::collections::HashSet<&str> =
            worklist().iter().map(|r| r.xml_id.as_str()).collect();
        assert_eq!(condition_rules().len(), distinct.len());
        let coded = condition_rules()
            .iter()
            .filter(|r| r.status == ConditionStatus::Coded)
            .count();
        // SE-11's 189 for RT Plan (111 coded) and SE-12's 302 (261 coded),
        // as in rules/README.md.
        assert_eq!(
            (
                condition_rules().len(),
                coded,
                condition_rules().len() - coded
            ),
            (491, 372, 119)
        );
    }

    #[test]
    fn every_rule_cites_a_worklist_row() {
        let rows: HashMap<&str, &WorklistRow> =
            worklist().iter().map(|r| (r.xml_id.as_str(), r)).collect();
        for rule in condition_rules() {
            let row = rows
                .get(rule.source.xml_id.as_str())
                .unwrap_or_else(|| panic!("{}: not in the worklist", rule.id));
            assert_eq!(rule.table, row.table, "{}", rule.id);
            let source = modules()
                .iter()
                .find(|m| m.xml_id == rule.source.xml_id)
                .unwrap();
            assert_eq!(rule.id, source.key(), "the key of the cited modules row");
            if let (Some(text), Some(condition)) = (worklist_condition(row), rule_condition(rule)) {
                assert!(
                    text.join(" ").contains(condition),
                    "{}: the condition is not the row's text",
                    rule.id
                );
            }
        }
    }

    #[test]
    fn relative_paths_stay_inside_their_rows() {
        let mut depths: HashMap<&str, usize> = HashMap::new();
        for row in worklist() {
            let depth = item_depth(row);
            depths
                .entry(row.xml_id.as_str())
                .and_modify(|d| *d = (*d).min(depth))
                .or_insert(depth);
        }
        for rule in condition_rules() {
            if let Some(expr) = &rule.expr {
                assert!(
                    expr.reach() <= depths[rule.source.xml_id.as_str()],
                    "{} reaches above the top level where it is shallowest",
                    rule.id
                );
            }
        }
    }

    #[cfg(not(feature = "standard-text"))]
    #[test]
    fn without_the_feature_there_is_no_quoted_text() {
        assert!(!has_text());
        assert!(descriptions().is_empty());
        assert_eq!(
            description("C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)"),
            None
        );
        let gantry = module_rows(RT_BEAMS)
            .unwrap()
            .iter()
            .find(|r| r.tag == "(300A,011E)")
            .unwrap();
        assert_eq!(description_of(gantry), None);
        let listed = worklist_for(RT_PLAN)
            .into_iter()
            .find(|r| r.xml_id == gantry.xml_id)
            .unwrap();
        assert_eq!(worklist_condition(listed), None);
        let beams = iod_modules(RT_PLAN)
            .into_iter()
            .find(|r| r.module_table == RT_BEAMS)
            .unwrap();
        assert_eq!(iod_condition(beams), None);
        let rule = condition_rule(&gantry.xml_id).unwrap();
        assert_eq!(rule_condition(rule), None);
        let tppc = profile_rule("TPPC:042").unwrap();
        assert_eq!(profile_text(tppc), None);
        // The citation stands in for the text, and needs none.
        assert_eq!(citation_of(gantry).text(), "PS3.3 C.8.8.14, Table C.8-50");
    }

    fn references_dataset() -> Dataset<Reference> {
        serde_json::from_str(REFERENCES_JSON).unwrap()
    }

    fn reference_exclusions_dataset() -> Dataset<ReferenceExclusion> {
        serde_json::from_str(REFERENCE_EXCLUSIONS_JSON).unwrap()
    }

    /// The tag `(gggg,eeee)` as a number.
    fn tag_number(text: &str) -> u32 {
        u32::from_str_radix(&text[1..10].replace(',', ""), 16).unwrap()
    }

    #[test]
    fn the_references_follow_their_schema() {
        let dataset = references_dataset();
        assert_eq!(dataset.dataset, "references");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
        for table in &dataset.tables {
            assert!(dataset.rows.iter().any(|r| &r.table == table), "{table}");
        }
        assert_eq!(references(), dataset.rows.as_slice());
    }

    #[test]
    fn the_reference_exclusions_follow_their_schema() {
        let dataset = reference_exclusions_dataset();
        assert_eq!(dataset.dataset, "reference_exclusions");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
        for table in &dataset.tables {
            assert!(dataset.rows.iter().any(|r| &r.table == table), "{table}");
        }
        // Each exclusion cites its attribute's modules row, and that row is
        // the one its id names.
        for exclusion in reference_exclusions() {
            let row = modules()
                .iter()
                .find(|m| m.xml_id == exclusion.source.xml_id)
                .unwrap_or_else(|| panic!("{}: no modules row", exclusion.id));
            assert_eq!(row.key(), exclusion.id);
            assert_eq!(row.table, exclusion.table, "{}", exclusion.id);
            assert_eq!(row.tag, exclusion.tag, "{}", exclusion.id);
            let element = element(tag_number(&exclusion.tag)).unwrap();
            assert_eq!(element.keyword, exclusion.keyword, "{}", exclusion.id);
        }
    }

    #[test]
    fn every_reference_is_a_place_in_its_iod() {
        for row in references() {
            let key = row.key();
            let path: Vec<u32> = row.path.iter().map(|t| tag_number(t)).collect();
            let found = locate(&row.iod, &path);
            assert!(
                found.iter().any(|(iod, location)| {
                    iod.module_table == row.module
                        && iod.iod_name == row.iod_name
                        && location.row.xml_id == row.source.xml_id
                        && location.row.table == row.table
                        && location.row.occurrence == row.occurrence
                }),
                "{key}: not a place of its modules row in the IOD"
            );
            let element = element(tag_number(&row.tag)).unwrap();
            assert_eq!(element.vr, ["UI"], "{key}");
            assert_eq!(element.keyword, row.keyword, "{key}");
            assert_eq!(element.retired, row.retired, "{key}");
        }
    }

    #[test]
    fn every_reference_iod_has_references() {
        let names: std::collections::BTreeSet<&str> =
            references().iter().map(|r| r.iod_name.as_str()).collect();
        assert_eq!(
            names,
            schema::REFERENCE_IODS.into_iter().collect(),
            "every scoped IOD, and only those"
        );
        for name in schema::REFERENCE_IODS {
            let iod = iods().iter().find(|i| i.iod_name == name).unwrap();
            assert!(!references_for(&iod.iod).is_empty(), "{name}");
            assert!(
                references_for(&iod.iod).iter().all(|r| r.iod_name == name),
                "{name}"
            );
        }
        assert!(references_for("A.999-1").is_empty());
    }

    #[test]
    fn the_references_have_their_counts() {
        // The rows of the map for PS3.3 2026c, per IOD and target, as in
        // data/README.md.
        use ReferenceTarget::{FrameOfReference, Series, SopInstance, Study};
        let count = |name: &str, target: ReferenceTarget| {
            references()
                .iter()
                .filter(|r| r.iod_name == name && r.target == target)
                .count()
        };
        let expected: [(&str, [usize; 4]); 9] = [
            ("CT Image", [35, 4, 4, 0]),
            ("MR Image", [29, 4, 4, 0]),
            ("Positron Emission Tomography Image", [31, 4, 4, 0]),
            ("Nuclear Medicine Image", [28, 4, 4, 0]),
            ("RT Structure Set", [26, 6, 4, 2]),
            ("RT Plan", [35, 3, 3, 0]),
            ("RT Dose", [28, 3, 3, 0]),
            ("Spatial Registration", [23, 4, 4, 1]),
            ("Deformable Spatial Registration", [21, 4, 4, 1]),
        ];
        for (name, counts) in expected {
            let found = [SopInstance, Series, Study, FrameOfReference].map(|t| count(name, t));
            assert_eq!(
                found, counts,
                "{name}: sop_instance, series, study, frame_of_reference"
            );
        }
        assert_eq!(references().len(), 330);
        assert_eq!(reference_exclusions().len(), 10);
        assert!(references().iter().all(|r| !r.retired));
    }

    #[test]
    fn the_reference_spot_checks_pass() {
        let target = |iod: &str, path: &[&str]| -> Vec<(String, ReferenceTarget)> {
            references_for(iod)
                .into_iter()
                .filter(|r| r.path == path)
                .map(|r| (r.table.clone(), r.target))
                .collect()
        };
        let one = |table: &str, target: ReferenceTarget| vec![(table.to_owned(), target)];
        // RT Plan → structure set.
        assert_eq!(
            target(RT_PLAN, &["(300C,0060)", "(0008,1155)"]),
            one("10-11", ReferenceTarget::SopInstance)
        );
        // RT Dose → plan.
        assert_eq!(
            target("A.18.3-1", &["(300C,0002)", "(0008,1155)"]),
            one("10-11", ReferenceTarget::SopInstance)
        );
        // RT Structure Set → CT instances, through the Contour Image
        // Sequence of both the Referenced Frame of Reference Sequence and
        // the ROI Contour Sequence.
        let contour_images: Vec<(&str, ReferenceTarget)> = references_for("A.19.3-1")
            .into_iter()
            .filter(|r| {
                r.path
                    .ends_with(&["(3006,0016)".into(), "(0008,1155)".into()])
            })
            .map(|r| (r.module.as_str(), r.target))
            .collect();
        assert_eq!(
            contour_images,
            [
                ("C.8-41", ReferenceTarget::SopInstance),
                ("C.8-42", ReferenceTarget::SopInstance)
            ]
        );
        // RT Structure Set → Frame of Reference.
        assert_eq!(
            target("A.19.3-1", &["(3006,0010)", "(0020,0052)"]),
            one("C.8-41", ReferenceTarget::FrameOfReference)
        );
        // RT Structure Set → series.
        assert_eq!(
            target(
                "A.19.3-1",
                &["(3006,0010)", "(3006,0012)", "(3006,0014)", "(0020,000E)"]
            ),
            one("C.8-41", ReferenceTarget::Series)
        );
        // Spatial Registration → Frame of Reference.
        assert_eq!(
            target("A.39.1-1", &["(0070,0308)", "(0020,0052)"]),
            one("C.20.2-1", ReferenceTarget::FrameOfReference)
        );
        // The RT Referenced Study Sequence holds a Study Instance UID in its
        // Referenced SOP Instance UID (C.8.8.5).
        assert_eq!(
            target("A.19.3-1", &["(3006,0010)", "(3006,0012)", "(0008,1155)"]),
            one("10-11", ReferenceTarget::Study)
        );
        // An object's own UIDs are not references.
        assert!(target("A.19.3-1", &["(0020,0052)"]).is_empty());
        assert!(target("A.3-1", &["(0008,0018)"]).is_empty());
    }

    #[test]
    fn class_uids_and_identifiers_inside_objects_are_excluded() {
        let excluded = |id: &str| reference_exclusions().iter().any(|e| e.id == id);
        assert!(excluded("10-11|(0008,1150)"), "Referenced SOP Class UID");
        assert!(excluded("C.8-49|(300A,0070)/(300C,0004)/(300A,0083)"));
        assert!(
            references().iter().all(|r| r.tag != "(0008,1150)"),
            "no class UID is mapped"
        );
    }

    /// The `sources` dataset, which only the extractor's diff and these tests
    /// read, so it is not compiled into the crate.
    #[cfg(feature = "standard-text")]
    const SOURCES_JSON: &str =
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/text/sources.json"));

    /// The edition diff report, which only this test module reads.
    const EDITION_DIFF: &str =
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/edition-diff.md"));

    #[cfg(feature = "standard-text")]
    #[test]
    fn the_sources_dataset_follows_its_schema() {
        let dataset: Dataset<SourceText> = serde_json::from_str(SOURCES_JSON).unwrap();
        assert_eq!(dataset.dataset, "sources");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3, PS3.5");
        assert_eq!(dataset.violations(), Vec::<String>::new());
        assert!(dataset.tables.is_sorted(), "the tables are sorted");
        for table in &dataset.tables {
            assert!(dataset.rows.iter().any(|r| &r.table == table), "{table}");
        }
        let gantry_angle = dataset
            .rows
            .iter()
            .find(|r| r.location == "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)")
            .expect("Gantry Angle's condition is cited");
        assert!(
            gantry_angle.text[0].starts_with(">>Gantry Angle | (300A,011E) | 1C | "),
            "{:?}",
            gantry_angle.text
        );
    }

    /// The pull-request gate runs this test, so a change of the pinned
    /// edition cannot merge without a report written for it. The report
    /// cites the text that changed and quotes none of it, so it is in the
    /// data folder, which the public tree has.
    #[test]
    fn the_edition_diff_report_is_for_the_pinned_edition() {
        let first = EDITION_DIFF.lines().next().unwrap_or_default();
        assert_eq!(
            schema::edition_diff_new_edition(first),
            Some(pin().edition.as_str()),
            "data/{} starts {first:?}, which is not a report for edition {}: run \
             `standard-extract diff` (see data/README.md)",
            schema::EDITION_DIFF_FILE,
            pin().edition
        );
    }

    #[test]
    fn the_sections_dataset_names_the_section_of_every_table() {
        let dataset: Dataset<TableSection> = serde_json::from_str(SECTIONS_JSON).unwrap();
        assert_eq!(dataset.dataset, "sections");
        assert_eq!(dataset.edition, EDITION);
        assert_eq!(dataset.part, "PS3.3");
        assert_eq!(dataset.violations(), Vec::<String>::new());
        for table in modules_file().tables.iter().chain(&iods_dataset().tables) {
            assert!(table_section(table).is_some(), "{table}");
        }
        assert_eq!(table_section("C.7-1").unwrap().section, "C.7.1.1");
        assert_eq!(table_section("10-18").unwrap().section, "10.15");
        assert_eq!(table_section("A.20.3-1").unwrap().section, "A.20.3");
        assert_eq!(table_section("table C.7-1"), None);
    }

    // @unit: the citation an app shows in place of a definition it does not
    // bundle.
    #[test]
    fn an_attribute_is_cited_by_part_section_and_table_with_its_page() {
        let gantry = module_rows(RT_BEAMS)
            .unwrap()
            .iter()
            .find(|r| r.tag == "(300A,011E)")
            .unwrap();
        let citation = citation_of(gantry);
        assert_eq!(citation.text(), "PS3.3 C.8.8.14, Table C.8-50");
        assert_eq!(citation.to_string(), citation.text());
        assert_eq!(
            citation.url,
            "https://dicom.nema.org/medical/dicom/2026c/output/html/part03.html#table_C.8-50"
        );
        // A macro's attribute is cited by the macro's table, wherever it is
        // included.
        let found = locate(RT_PLAN, &[0x0010_0024, 0x0040_0033]);
        assert!(!found.is_empty());
        assert_eq!(
            citation_of(found[0].1.row).text(),
            "PS3.3 10.15, Table 10-18"
        );
        assert_eq!(table_citation("C.7-1").text(), "PS3.3 C.7.1.1, Table C.7-1");
        let unknown = table_citation("Z.1-1");
        assert_eq!(unknown.text(), "PS3.3 Table Z.1-1");
        assert!(unknown.url.ends_with("part03.html#table_Z.1-1"));
    }

    #[test]
    fn the_text_lookups_find_nothing_for_an_unknown_row() {
        assert_eq!(module_row_by_xml_id("para_none"), None);
        let gantry = module_rows(RT_BEAMS)
            .unwrap()
            .iter()
            .find(|r| r.tag == "(300A,011E)")
            .unwrap();
        assert_eq!(module_row_by_xml_id(&gantry.xml_id), Some(*gantry));
        let unknown = WorklistRow {
            xml_id: "para_none".into(),
            ..worklist()[0].clone()
        };
        assert_eq!(worklist_condition(&unknown), None);
    }

    #[cfg(feature = "standard-text")]
    fn quoted_dataset(json: &str) -> Dataset<QuotedText> {
        serde_json::from_str(json).unwrap()
    }

    #[cfg(feature = "standard-text")]
    #[test]
    fn the_text_files_follow_their_schema() {
        for (json, name, part) in [
            (IOD_CONDITIONS_JSON, "iod_conditions", "PS3.3"),
            (RULE_CONDITIONS_JSON, "rule_conditions", "PS3.3"),
            (PROFILE_TEXT_JSON, "ihe_ro", schema::IHE_RO_PART),
        ] {
            let dataset = quoted_dataset(json);
            assert_eq!(dataset.dataset, name);
            assert_eq!(dataset.edition, EDITION, "{name}");
            assert_eq!(dataset.part, part, "{name}");
            assert_eq!(dataset.violations(), Vec::<String>::new(), "{name}");
        }
        assert!(has_text());
    }

    /// Each text belongs to a row, and each row that has text finds it.
    #[cfg(feature = "standard-text")]
    #[test]
    fn every_row_finds_its_text_and_no_text_is_left_over() {
        let keys = |json: &str| -> std::collections::BTreeSet<String> {
            quoted_dataset(json)
                .rows
                .into_iter()
                .map(|r| r.key)
                .collect()
        };
        let iods_with_text: std::collections::BTreeSet<String> = iods()
            .iter()
            .filter(|row| iod_condition(row).is_some())
            .map(schema::Row::key)
            .collect();
        assert_eq!(iods_with_text, keys(IOD_CONDITIONS_JSON));
        assert!(
            iods()
                .iter()
                .filter(|row| row.usage == "C")
                .all(|row| iod_condition(row).is_some()),
            "every conditional module has its condition"
        );
        let rules: std::collections::BTreeSet<String> =
            condition_rules().iter().map(schema::Row::key).collect();
        assert_eq!(rules, keys(RULE_CONDITIONS_JSON));
        assert!(
            condition_rules()
                .iter()
                .all(|r| rule_condition(r).is_some())
        );
        let profile: std::collections::BTreeSet<String> =
            profile_rules().iter().map(|r| r.id.clone()).collect();
        assert_eq!(profile, keys(PROFILE_TEXT_JSON));
        assert!(profile_rules().iter().all(|r| profile_text(r).is_some()));
        for row in worklist() {
            let condition = worklist_condition(row);
            assert!(
                condition.is_some_and(|text| !text.is_empty()),
                "{}",
                schema::Row::key(row)
            );
        }
    }

    /// Fails if a structured file or rules file holds a string of more than
    /// 80 characters that is, or has a sentence that is, text quoted in the
    /// text folder, or if the edition diff report holds one anywhere: quoted
    /// text belongs there only.
    #[cfg(feature = "standard-text")]
    #[test]
    fn no_structured_file_holds_text_quoted_in_the_text_folder() {
        fn sentences(text: &str) -> impl Iterator<Item = &str> {
            text.split(". ").map(str::trim).filter(|s| s.len() > 80)
        }
        let mut quoted: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let iod_conditions = quoted_dataset(IOD_CONDITIONS_JSON);
        let rule_conditions = quoted_dataset(RULE_CONDITIONS_JSON);
        let profile = quoted_dataset(PROFILE_TEXT_JSON);
        let sources: Dataset<SourceText> = serde_json::from_str(SOURCES_JSON).unwrap();
        let texts = descriptions()
            .iter()
            .flat_map(|d| d.paragraphs.iter().map(String::as_str))
            .chain(
                [&iod_conditions, &rule_conditions, &profile]
                    .into_iter()
                    .flat_map(|d| d.rows.iter().map(|r| r.text.as_str())),
            )
            .chain(
                sources
                    .rows
                    .iter()
                    .flat_map(|r| r.text.iter().map(String::as_str)),
            );
        for text in texts {
            if text.len() > 80 {
                quoted.insert(text);
            }
            quoted.extend(sentences(text));
        }
        assert!(quoted.len() > 1000);
        for text in &quoted {
            assert!(
                !EDITION_DIFF.contains(text),
                "data/{} quotes the Standard: {text:?}",
                schema::EDITION_DIFF_FILE
            );
        }

        fn strings<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a str>) {
            match value {
                serde_json::Value::String(text) => out.push(text),
                serde_json::Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
                serde_json::Value::Object(map) => map.values().for_each(|v| strings(v, out)),
                _ => {}
            }
        }
        for (file, json) in [
            ("data/elements.json", ELEMENTS_JSON),
            ("data/uids.json", UIDS_JSON),
            ("data/iods.json", IODS_JSON),
            ("data/modules.json", MODULES_JSON),
            ("data/sop_classes.json", SOP_CLASSES_JSON),
            ("data/values.json", VALUES_JSON),
            ("data/deid.json", DEID_JSON),
            ("data/sections.json", SECTIONS_JSON),
            ("data/context_groups.json", CONTEXT_GROUPS_JSON),
            ("data/worklist_1c2c.json", WORKLIST_JSON),
            ("rules/vr.json", VR_RULES_JSON),
            ("rules/charsets.json", CHARSETS_JSON),
            ("rules/conditions.json", CONDITIONS_JSON),
            ("rules/references.json", REFERENCES_JSON),
            ("rules/reference_exclusions.json", REFERENCE_EXCLUSIONS_JSON),
            ("rules/ihe_ro.json", PROFILE_RULES_JSON),
        ] {
            let value: serde_json::Value = serde_json::from_str(json).unwrap();
            let mut found = Vec::new();
            strings(&value, &mut found);
            for text in found {
                let copied = quoted.contains(text) || sentences(text).any(|s| quoted.contains(s));
                assert!(!copied, "{file} quotes the Standard: {text:?}");
            }
        }
    }
}
