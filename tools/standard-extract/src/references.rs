// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The candidates of the hand-curated reference map
//! (`crates/sigiledit-standard/rules/references.json`), and the check that
//! each one is either in the map or excluded with a reason.
//!
//! The map is never written here. The candidates come from the `iods`,
//! `modules` and `elements` datasets, so PS3.3 is not read again: each
//! module of each scoped IOD is expanded, and an attribute is a candidate
//! when its PS3.6 entry is a UI attribute that either
//!
//! - (a) is named `Referenced …`, at any depth, or
//! - (b) is named `… Study Instance UID`, `… Series Instance UID`,
//!   `… SOP Instance UID` or `… Frame of Reference UID`, unless it is one of
//!   the object's own UIDs at the top level of the data set.
//!
//! Rule (a) is the one the story names. Rule (b) catches the references it
//! misses, such as Frame of Reference UID inside Referenced Frame of
//! Reference Sequence, so they are checked for completeness too.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use sigiledit_standard::schema::Row;
use sigiledit_standard::{
    Dataset, Element, Iod, IodRowKind, ModuleAttribute, ModuleIndex, Reference, ReferenceExclusion,
    ReferenceTarget, Source,
};

/// The tags of an object's own UIDs, which rule (b) leaves out at the top
/// level: SOP Instance UID, Study Instance UID, Series Instance UID and
/// Frame of Reference UID.
pub const OWN_UIDS: [&str; 4] = ["(0008,0018)", "(0020,000D)", "(0020,000E)", "(0020,0052)"];

/// The endings of the names rule (b) picks.
pub const UID_NAME_ENDINGS: [&str; 4] = [
    "Study Instance UID",
    "Series Instance UID",
    "SOP Instance UID",
    "Frame of Reference UID",
];

/// Which rule picked a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CandidateRule {
    /// A UI attribute named `Referenced …`.
    Referenced,
    /// A UI attribute named after one of the four kinds of UID, other than
    /// the object's own at the top level.
    UidName,
}

/// One place in a scoped IOD where a candidate attribute can be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The label of the IOD's module table, such as `A.20.3-1`.
    pub iod: String,
    /// The IOD's name as `iods` writes it.
    pub iod_name: String,
    /// The label of the module's table in the IOD.
    pub module: String,
    /// The tags from the top-level data set to the attribute, the attribute
    /// last.
    pub path: Vec<String>,
    /// The attribute's tag.
    pub tag: String,
    /// The attribute's keyword in PS3.6.
    pub keyword: String,
    /// The attribute's name in PS3.6.
    pub name: String,
    /// Whether PS3.6 retires the attribute.
    pub retired: bool,
    /// The table that defines the attribute.
    pub table: String,
    /// The key of the attribute's `modules` row.
    pub id: String,
    /// The `xml_id` of that row.
    pub xml_id: String,
    /// The `occurrence` of that row.
    pub occurrence: u32,
    /// The edition of the `modules` row.
    pub edition: String,
    /// The rule that picked it.
    pub rule: CandidateRule,
}

impl Candidate {
    /// The key a row of the map for this place has: `iod|module|path`, with
    /// `#n` for a repeat of the attribute's `modules` row.
    pub fn key(&self) -> String {
        let suffix = if self.occurrence > 1 {
            format!("#{}", self.occurrence)
        } else {
            String::new()
        };
        format!(
            "{}|{}|{}{suffix}",
            self.iod,
            self.module,
            self.path.join("/")
        )
    }

    /// A draft row of the map for this place, with `target`.
    pub fn draft(&self, target: ReferenceTarget) -> Reference {
        Reference {
            iod: self.iod.clone(),
            iod_name: self.iod_name.clone(),
            module: self.module.clone(),
            path: self.path.clone(),
            tag: self.tag.clone(),
            keyword: self.keyword.clone(),
            target,
            retired: self.retired,
            occurrence: self.occurrence,
            table: self.table.clone(),
            source: self.source(),
        }
    }

    /// A draft exclusion of this candidate's attribute row, with `reason`.
    pub fn exclusion(&self, reason: &str) -> ReferenceExclusion {
        ReferenceExclusion {
            id: self.id.clone(),
            table: self.table.clone(),
            tag: self.tag.clone(),
            keyword: self.keyword.clone(),
            reason: reason.to_owned(),
            source: self.source(),
        }
    }

    fn source(&self) -> Source {
        Source {
            edition: self.edition.clone(),
            part: "PS3.3".to_owned(),
            xml_id: self.xml_id.clone(),
        }
    }
}

/// The rule that makes the attribute `element`, at `depth`, a candidate.
pub fn candidate_rule(element: &Element, depth: usize) -> Option<CandidateRule> {
    if element.vr != ["UI"] {
        return None;
    }
    if element.name.starts_with("Referenced ") {
        return Some(CandidateRule::Referenced);
    }
    let own = depth == 0 && OWN_UIDS.contains(&element.tag.as_str());
    if !own && UID_NAME_ENDINGS.iter().any(|e| element.name.ends_with(e)) {
        return Some(CandidateRule::UidName);
    }
    None
}

/// Every candidate of the IODs named `names`, as `iods` writes them, IOD by
/// IOD and module by module in the order of `iods`.
///
/// It fails if a name is not an IOD of `iods`, a module does not expand, or
/// a named IOD has functional group macros: none of the scoped IODs has, and
/// widening the scope to one that does needs a decision on how its paths
/// start.
pub fn reference_candidates(
    iods: &Dataset<Iod>,
    modules: &Dataset<ModuleAttribute>,
    elements: &Dataset<Element>,
    names: &[&str],
) -> Result<Vec<Candidate>, String> {
    let index = ModuleIndex::new(&modules.rows);
    let by_tag: HashMap<&str, &Element> =
        elements.rows.iter().map(|e| (e.tag.as_str(), e)).collect();
    let mut out = Vec::new();
    for name in names {
        let modules_of: Vec<&Iod> = iods.rows.iter().filter(|r| r.iod_name == *name).collect();
        if modules_of.is_empty() {
            return Err(format!("there is no IOD named {name:?} in iods"));
        }
        for iod in modules_of {
            if iod.kind == IodRowKind::FunctionalGroup {
                return Err(format!(
                    "{}: {name} has the functional group macro {}, which the reference map \
                     does not cover",
                    iod.iod, iod.module_table
                ));
            }
            let locations = index.expand(&iod.module_table).ok_or_else(|| {
                format!(
                    "{}: the module {} does not expand",
                    iod.iod, iod.module_table
                )
            })?;
            for location in locations {
                let row = location.row;
                let Some(element) = by_tag.get(row.tag.as_str()) else {
                    continue;
                };
                let Some(rule) = candidate_rule(element, location.depth()) else {
                    continue;
                };
                out.push(Candidate {
                    iod: iod.iod.clone(),
                    iod_name: iod.iod_name.clone(),
                    module: iod.module_table.clone(),
                    path: location
                        .full_path()
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    tag: row.tag.clone(),
                    keyword: element.keyword.clone(),
                    name: element.name.clone(),
                    retired: element.retired,
                    table: row.table.clone(),
                    id: row.key(),
                    xml_id: row.xml_id.clone(),
                    occurrence: row.occurrence,
                    edition: row.edition.clone(),
                    rule,
                });
            }
        }
    }
    Ok(out)
}

/// What the map and the exclusions say of a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// A row of the map has its key.
    Mapped,
    /// An exclusion cites its attribute row.
    Excluded,
    /// Neither: it has to be added or excluded.
    New,
}

/// The status of each candidate, in order.
pub fn candidate_statuses(
    candidates: &[Candidate],
    references: &Dataset<Reference>,
    exclusions: &Dataset<ReferenceExclusion>,
) -> Vec<Status> {
    let mapped: HashSet<String> = references.rows.iter().map(Row::key).collect();
    let excluded: HashSet<&str> = exclusions
        .rows
        .iter()
        .map(|e| e.source.xml_id.as_str())
        .collect();
    candidates
        .iter()
        .map(|c| {
            if mapped.contains(&c.key()) {
                Status::Mapped
            } else if excluded.contains(c.xml_id.as_str()) {
                Status::Excluded
            } else {
                Status::New
            }
        })
        .collect()
}

/// Every way the map and the exclusions fail to cover `candidates` exactly,
/// one message each: a candidate neither mapped nor excluded, one both
/// mapped and excluded, a row of the map that is no candidate, and an
/// exclusion that matches no candidate or names another row than the
/// candidate it cites. Empty when every candidate is decided once.
pub fn reference_coverage(
    candidates: &[Candidate],
    references: &Dataset<Reference>,
    exclusions: &Dataset<ReferenceExclusion>,
) -> Vec<String> {
    let mut found = Vec::new();
    let mapped: HashSet<String> = references.rows.iter().map(Row::key).collect();
    let excluded: HashMap<&str, &ReferenceExclusion> = exclusions
        .rows
        .iter()
        .map(|e| (e.source.xml_id.as_str(), e))
        .collect();
    let mut keys = HashSet::new();
    let mut cited = HashSet::new();
    let mut mismatched = BTreeSet::new();
    for candidate in candidates {
        let key = candidate.key();
        let exclusion = excluded.get(candidate.xml_id.as_str());
        match (mapped.contains(&key), exclusion) {
            (false, None) => found.push(format!(
                "{key}: {} ({}) is neither in the map nor excluded",
                candidate.name, candidate.id
            )),
            (true, Some(_)) => found.push(format!(
                "{key}: is in the map, but its row {} is excluded",
                candidate.id
            )),
            _ => {}
        }
        if let Some(exclusion) = exclusion {
            if exclusion.id != candidate.id
                || exclusion.table != candidate.table
                || exclusion.tag != candidate.tag
            {
                mismatched.insert(format!(
                    "the exclusion {} cites the xml:id of {}",
                    exclusion.id, candidate.id
                ));
            }
            cited.insert(candidate.xml_id.as_str());
        }
        keys.insert(key);
    }
    for row in &references.rows {
        let key = row.key();
        if !keys.contains(&key) {
            found.push(format!("{key}: is in the map, but is no candidate"));
        }
    }
    for exclusion in &exclusions.rows {
        if !cited.contains(exclusion.source.xml_id.as_str()) {
            found.push(format!(
                "the exclusion {} matches no candidate",
                exclusion.id
            ));
        }
    }
    found.extend(mismatched);
    found
}

/// The target a candidate most likely has, from its name, for the curator
/// to confirm. `None` where the name does not say.
pub fn proposed_target(candidate: &Candidate) -> Option<ReferenceTarget> {
    let name = candidate.name.as_str();
    if name.ends_with("SOP Instance UID") {
        Some(ReferenceTarget::SopInstance)
    } else if name.ends_with("Frame of Reference UID") {
        Some(ReferenceTarget::FrameOfReference)
    } else if name.ends_with("Series Instance UID") {
        Some(ReferenceTarget::Series)
    } else if name.ends_with("Study Instance UID") {
        Some(ReferenceTarget::Study)
    } else {
        None
    }
}

/// The number of rows of the map for each IOD name and target.
pub fn reference_counts(references: &[Reference]) -> BTreeMap<(String, ReferenceTarget), usize> {
    let mut counts = BTreeMap::new();
    for row in references {
        *counts
            .entry((row.iod_name.clone(), row.target))
            .or_default() += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use sigiledit_standard::ModuleRowKind;
    use sigiledit_standard::schema::REFERENCE_IODS;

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

    fn element(tag: &str, name: &str, vr: &str) -> Element {
        Element {
            tag: tag.into(),
            keyword: name.replace(' ', ""),
            name: name.into(),
            vr: vec![vr.into()],
            vm: "1".into(),
            retired: false,
            note: String::new(),
            edition: "2026c".into(),
            table: "6-1".into(),
            xml_id: "para_element".into(),
        }
    }

    fn elements() -> Dataset<Element> {
        dataset(
            "elements",
            &["6-1"],
            vec![
                element("(0008,0018)", "SOP Instance UID", "UI"),
                element("(0008,1115)", "Referenced Series Sequence", "SQ"),
                element("(0008,1150)", "Referenced SOP Class UID", "UI"),
                element("(0008,1155)", "Referenced SOP Instance UID", "UI"),
                element("(0020,000E)", "Series Instance UID", "UI"),
                element("(0020,0052)", "Frame of Reference UID", "UI"),
                element(
                    "(0020,0200)",
                    "Synchronization Frame of Reference UID",
                    "UI",
                ),
                element(
                    "(3006,0010)",
                    "Referenced Frame of Reference Sequence",
                    "SQ",
                ),
                element("(300A,0013)", "Dose Reference UID", "UI"),
            ],
        )
    }

    fn row(table: &str, path: &[&str], tag: &str) -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Attribute,
            depth: path.len() as u32,
            path: path.iter().map(|t| t.to_string()).collect(),
            tag: tag.into(),
            name: "Name".into(),
            attribute_type: "1".into(),
            include: String::new(),
            cid: String::new(),
            occurrence: 1,
            edition: "2026c".into(),
            table: table.into(),
            xml_id: format!("para_{}_{}", table.replace('.', "_"), &tag[1..10]).replace(',', "_"),
        }
    }

    fn include(table: &str, path: &[&str], target: &str) -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Include,
            tag: String::new(),
            attribute_type: String::new(),
            include: target.into(),
            ..row(table, path, "(0000,0000)")
        }
    }

    /// A module with the object's own UIDs, a reference sequence that
    /// includes a macro with a series reference, a Referenced SOP Instance
    /// UID at the top level, a Synchronization Frame of Reference UID and a
    /// UID that is no reference; the macro has a class and an instance UID.
    fn modules() -> Dataset<ModuleAttribute> {
        dataset(
            "modules",
            &["C.1-1", "10-1"],
            vec![
                row("C.1-1", &[], "(0008,0018)"),
                row("C.1-1", &[], "(0020,000E)"),
                row("C.1-1", &[], "(0020,0052)"),
                row("C.1-1", &[], "(0008,1155)"),
                row("C.1-1", &[], "(0020,0200)"),
                row("C.1-1", &[], "(300A,0013)"),
                row("C.1-1", &[], "(3006,0010)"),
                row("C.1-1", &["(3006,0010)"], "(0020,0052)"),
                row("C.1-1", &["(3006,0010)"], "(0008,1115)"),
                include("C.1-1", &["(3006,0010)", "(0008,1115)"], "10-1"),
                row("10-1", &[], "(0020,000E)"),
                row("10-1", &[], "(0008,1150)"),
                row("10-1", &[], "(0008,1155)"),
            ],
        )
    }

    fn iod(name: &str, table: &str, module: &str, kind: IodRowKind) -> Iod {
        Iod {
            iod: table.into(),
            iod_name: name.into(),
            ie: "Image".into(),
            module: "Module".into(),
            module_table: module.into(),
            usage: "M".into(),
            kind,
            edition: "2026c".into(),
            table: table.into(),
            xml_id: "para_iod".into(),
        }
    }

    fn iods() -> Dataset<Iod> {
        dataset(
            "iods",
            &["A.1-1", "A.2-1"],
            vec![
                iod("Image", "A.1-1", "C.1-1", IodRowKind::Module),
                iod("Enhanced", "A.2-1", "C.1-1", IodRowKind::Module),
                iod("Enhanced", "A.2-1", "10-1", IodRowKind::FunctionalGroup),
            ],
        )
    }

    fn candidates() -> Vec<Candidate> {
        reference_candidates(&iods(), &modules(), &elements(), &["Image"]).unwrap()
    }

    #[test]
    fn the_candidates_are_the_referenced_and_uid_named_attributes() {
        let found: Vec<(String, CandidateRule)> =
            candidates().iter().map(|c| (c.key(), c.rule)).collect();
        assert_eq!(
            found,
            [
                (
                    "A.1-1|C.1-1|(0008,1155)".to_owned(),
                    CandidateRule::Referenced
                ),
                ("A.1-1|C.1-1|(0020,0200)".to_owned(), CandidateRule::UidName),
                (
                    "A.1-1|C.1-1|(3006,0010)/(0020,0052)".to_owned(),
                    CandidateRule::UidName
                ),
                (
                    "A.1-1|C.1-1|(3006,0010)/(0008,1115)/(0020,000E)".to_owned(),
                    CandidateRule::UidName
                ),
                (
                    "A.1-1|C.1-1|(3006,0010)/(0008,1115)/(0008,1150)".to_owned(),
                    CandidateRule::Referenced
                ),
                (
                    "A.1-1|C.1-1|(3006,0010)/(0008,1115)/(0008,1155)".to_owned(),
                    CandidateRule::Referenced
                ),
            ]
        );
        // A row reached through an include keeps its own table and row.
        let series = &candidates()[3];
        assert_eq!(series.table, "10-1");
        assert_eq!(series.id, "10-1|(0020,000E)");
        assert_eq!(series.module, "C.1-1");
        assert_eq!(series.keyword, "SeriesInstanceUID");
    }

    #[test]
    fn a_sequence_or_an_own_uid_is_no_candidate() {
        let elements = elements();
        let find = |tag: &str| elements.rows.iter().find(|e| e.tag == tag).unwrap();
        assert_eq!(candidate_rule(find("(3006,0010)"), 0), None, "a sequence");
        assert_eq!(candidate_rule(find("(0020,000E)"), 0), None, "own series");
        assert_eq!(candidate_rule(find("(0008,0018)"), 0), None, "own instance");
        assert_eq!(
            candidate_rule(find("(0008,0018)"), 1),
            Some(CandidateRule::UidName),
            "an instance UID in a sequence"
        );
        assert_eq!(candidate_rule(find("(300A,0013)"), 1), None);
    }

    #[test]
    fn an_unknown_iod_or_a_functional_group_fails() {
        let error =
            reference_candidates(&iods(), &modules(), &elements(), &["Nothing"]).unwrap_err();
        assert!(error.contains("no IOD named \"Nothing\""), "{error}");
        let error =
            reference_candidates(&iods(), &modules(), &elements(), &["Enhanced"]).unwrap_err();
        assert!(error.contains("functional group macro 10-1"), "{error}");
    }

    #[test]
    fn targets_are_proposed_from_the_name() {
        let proposed: Vec<Option<ReferenceTarget>> =
            candidates().iter().map(proposed_target).collect();
        assert_eq!(
            proposed,
            [
                Some(ReferenceTarget::SopInstance),
                Some(ReferenceTarget::FrameOfReference),
                Some(ReferenceTarget::FrameOfReference),
                Some(ReferenceTarget::Series),
                None,
                Some(ReferenceTarget::SopInstance),
            ]
        );
    }

    /// A map and exclusions that cover the fixture's candidates exactly.
    fn covering() -> (Dataset<Reference>, Dataset<ReferenceExclusion>) {
        let candidates = candidates();
        let mut references = Vec::new();
        let mut exclusions = Vec::new();
        for candidate in &candidates {
            match proposed_target(candidate) {
                Some(target) if candidate.tag != "(0020,0200)" => {
                    references.push(candidate.draft(target))
                }
                _ => exclusions.push(candidate.exclusion("Not a reference.")),
            }
        }
        (
            dataset("references", &["C.1-1", "10-1"], references),
            dataset("reference_exclusions", &["C.1-1", "10-1"], exclusions),
        )
    }

    #[test]
    fn a_map_that_decides_every_candidate_once_covers_them() {
        let (references, exclusions) = covering();
        assert_eq!(references.violations(), Vec::<String>::new());
        assert_eq!(exclusions.violations(), Vec::<String>::new());
        assert_eq!(
            reference_coverage(&candidates(), &references, &exclusions),
            Vec::<String>::new()
        );
        assert_eq!(references.rows.len(), 4);
        assert_eq!(
            candidate_statuses(&candidates(), &references, &exclusions),
            [
                Status::Mapped,
                Status::Excluded,
                Status::Mapped,
                Status::Mapped,
                Status::Excluded,
                Status::Mapped,
            ]
        );
        let counts = reference_counts(&references.rows);
        assert_eq!(
            counts.get(&("Image".to_owned(), ReferenceTarget::SopInstance)),
            Some(&2)
        );
    }

    #[test]
    fn coverage_reports_each_gap() {
        let candidates = candidates();
        let (mut references, mut exclusions) = covering();
        // A candidate left out of both.
        references.rows.remove(0);
        // A candidate both mapped and excluded.
        exclusions
            .rows
            .push(candidates[3].exclusion("Not a reference."));
        // A stale exclusion.
        let mut stale = candidates[1].exclusion("Gone.");
        stale.source.xml_id = "para_gone".into();
        exclusions.rows.push(stale);
        // A row of the map that is no candidate.
        let mut extra = candidates[0].draft(ReferenceTarget::SopInstance);
        extra.path = vec!["(0008,0018)".into()];
        extra.tag = "(0008,0018)".into();
        references.rows.push(extra);

        let found = reference_coverage(&candidates, &references, &exclusions);
        let expected = [
            "A.1-1|C.1-1|(0008,1155): Referenced SOP Instance UID (C.1-1|(0008,1155)) is neither",
            "A.1-1|C.1-1|(3006,0010)/(0008,1115)/(0020,000E): is in the map, but its row \
             10-1|(0020,000E) is excluded",
            "A.1-1|C.1-1|(0008,0018): is in the map, but is no candidate",
            "the exclusion C.1-1|(0020,0200) matches no candidate",
        ];
        for message in expected {
            assert!(
                found.iter().any(|f| f.starts_with(message)),
                "{message}\nin {found:#?}"
            );
        }
        assert_eq!(found.len(), expected.len(), "{found:#?}");
    }

    fn bundled<R: serde::de::DeserializeOwned>(json: &str) -> Dataset<R> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn every_candidate_is_mapped_or_excluded() {
        let candidates = reference_candidates(
            &bundled(sigiledit_standard::IODS_JSON),
            &bundled(sigiledit_standard::MODULES_JSON),
            &bundled(sigiledit_standard::ELEMENTS_JSON),
            &REFERENCE_IODS,
        )
        .unwrap();
        let references: Dataset<Reference> = bundled(sigiledit_standard::REFERENCES_JSON);
        let exclusions: Dataset<ReferenceExclusion> =
            bundled(sigiledit_standard::REFERENCE_EXCLUSIONS_JSON);
        assert_eq!(
            reference_coverage(&candidates, &references, &exclusions),
            Vec::<String>::new(),
            "run `cargo run -p standard-extract -- candidates` to list them"
        );
        // Rule (a), the story's, picks candidates in every scoped IOD.
        for name in REFERENCE_IODS {
            assert!(
                candidates
                    .iter()
                    .any(|c| c.iod_name == name && c.rule == CandidateRule::Referenced),
                "{name}"
            );
        }
    }
}
