// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The content requirements of the IHE-RO profiles BRTO-II, MMRO-III and
//! TPPC (requirement 13.1), as hand-coded rules.
//!
//! Each rule of `rules/ihe_ro.json` ([`profile_rules`]) is one requirement
//! one of the profiles places on a DICOM object, cited by its section of the
//! IHE-RO Technical Framework, Revision 3.0, whose documents
//! `rules/README.md` pins. A rule is coded with the expressions of
//! [`crate::condition`], which state what must hold, or is marked not
//! checkable with the reason. This module only loads the rules; checking
//! loaded objects against the selected profiles is the app's job.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::condition::{AttributeTree, evaluate};
use crate::schema::{ConditionStatus, Dataset, IHE_RO_DOCUMENTS, Profile, ProfileRule};

/// Where IHE publishes the pinned documents of the IHE-RO Technical
/// Framework, each under its file name ([`IHE_RO_FILES`]), as
/// `rules/README.md` records it.
pub const IHE_RO_SOURCE: &str = "https://www.ihe.net/uploadedFiles/Documents/Radiation_Oncology/";

/// The file name of each pinned document, in the order of
/// [`IHE_RO_DOCUMENTS`], as `rules/README.md` pins it.
pub const IHE_RO_FILES: [&str; 3] = [
    "IHE_RO_TF_Rev3-0_Vol1_FT_2025-09-05.pdf",
    "IHE_RO_TF_Rev3-0_Vol2_FT_2025-09-05.pdf",
    "IHE_RO_TF_Rev3-0_Vol3_FT_2025-09-05.pdf",
];

/// The address of the pinned IHE-RO document `table` (`RO TF-1`, `RO TF-2`
/// or `RO TF-3`), or `None` for another name.
pub fn ihe_ro_document_url(table: &str) -> Option<String> {
    let index = IHE_RO_DOCUMENTS.iter().position(|d| *d == table)?;
    Some(format!("{IHE_RO_SOURCE}{}", IHE_RO_FILES[index]))
}

struct ProfileRules {
    dataset: Dataset<ProfileRule>,
    by_id: HashMap<String, usize>,
}

fn index() -> &'static ProfileRules {
    static INDEX: OnceLock<ProfileRules> = OnceLock::new();
    INDEX.get_or_init(|| {
        let dataset: Dataset<ProfileRule> = serde_json::from_str(crate::PROFILE_RULES_JSON)
            .unwrap_or_else(|e| panic!("rules/ihe_ro.json does not load: {e}"));
        let by_id = dataset
            .rows
            .iter()
            .enumerate()
            .map(|(index, rule)| (rule.id.clone(), index))
            .collect();
        ProfileRules { dataset, by_id }
    })
}

/// Every IHE-RO profile rule, coded or not checkable, profile by profile and
/// in the order of the documents.
pub fn profile_rules() -> &'static [ProfileRule] {
    &index().dataset.rows
}

/// The rules of `profile`, in the order of the documents.
pub fn profile_rules_for(profile: Profile) -> Vec<&'static ProfileRule> {
    profile_rules()
        .iter()
        .filter(|rule| rule.profile == profile)
        .collect()
}

/// The rule whose id is `id`, such as `TPPC:042`.
pub fn profile_rule(id: &str) -> Option<&'static ProfileRule> {
    let index = index();
    index.by_id.get(id).map(|&i| &index.dataset.rows[i])
}

impl ProfileRule {
    /// Whether the object meets the requirement at one item that holds, or
    /// would hold, the rule's attribute; `None` for a rule that is not
    /// checkable.
    ///
    /// `scope` is as for [`evaluate`]: the chain of data sets from the top
    /// level to that item. A rule applies at each item reached through the
    /// sequences of its `path` (the top-level data set for a top-level
    /// attribute), in an object of one of its `iods`.
    pub fn is_met(&self, scope: &[&dyn AttributeTree]) -> Option<bool> {
        match (self.status, &self.expr) {
            (ConditionStatus::Coded, Some(expr)) => Some(evaluate(expr, scope)),
            _ => None,
        }
    }

    /// The rule's source as a warning cites it: *IHE-RO TPPC · RO TF-3 §
    /// 7.4.4.1.2*.
    pub fn citation(&self) -> String {
        format!(
            "IHE-RO {} · {} § {}",
            self.profile.id(),
            self.table,
            self.section
        )
    }

    /// The address of the pinned document the rule cites. A PDF has no
    /// address for a section, so the [`ProfileRule::citation`] names it.
    pub fn source_url(&self) -> String {
        ihe_ro_document_url(&self.table).unwrap_or_else(|| IHE_RO_SOURCE.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use serde_json::Value;

    use super::*;
    use crate::schema::{Expr, IHE_RO_DOCUMENTS, IHE_RO_PART, Row, is_sha256};
    use crate::tag::TagPattern;
    use crate::test_tree::Tree;

    fn dataset() -> Dataset<ProfileRule> {
        serde_json::from_str(crate::PROFILE_RULES_JSON).unwrap()
    }

    fn tag(text: &str) -> u32 {
        TagPattern::parse(text)
            .filter(TagPattern::is_exact)
            .unwrap_or_else(|| panic!("{text} is not a tag"))
            .value
    }

    /// Every tag an expression reads, sequences included.
    fn expr_tags(expr: &Expr, found: &mut Vec<String>) {
        match expr {
            Expr::Present { path } | Expr::Equals { path, .. } | Expr::ValueCount { path, .. } => {
                found.extend(path.last().cloned())
            }
            Expr::AnyItem { path, expr } => {
                found.extend(path.last().cloned());
                expr_tags(expr, found);
            }
            Expr::And { exprs } | Expr::Or { exprs } => {
                exprs.iter().for_each(|e| expr_tags(e, found))
            }
            Expr::Not { expr } => expr_tags(expr, found),
        }
    }

    #[test]
    fn the_profile_rules_follow_their_schema() {
        let dataset = dataset();
        assert_eq!(dataset.dataset, "ihe_ro");
        assert_eq!(dataset.edition, crate::EDITION);
        assert_eq!(dataset.part, IHE_RO_PART);
        assert_eq!(dataset.tables, IHE_RO_DOCUMENTS);
        assert_eq!(dataset.violations(), Vec::<String>::new());
        // Each profile's rules are numbered from 1, in the file's order.
        let mut next: BTreeMap<Profile, usize> = BTreeMap::new();
        for rule in profile_rules() {
            let number = next.entry(rule.profile).or_insert(0);
            *number += 1;
            assert_eq!(rule.id, format!("{}:{:03}", rule.profile.id(), number));
            assert_eq!(profile_rule(&rule.id), Some(rule));
        }
        // Every document the file lists is cited.
        for table in &dataset.tables {
            assert!(dataset.rows.iter().any(|r| &r.table == table), "{table}");
        }
        assert_eq!(profile_rule("TPPC:000"), None);
    }

    #[test]
    fn every_rule_names_iods_that_hold_its_attribute() {
        let retired = |text: &str| crate::element(tag(text)).is_some_and(|e| e.retired);
        // The attributes found only through the exception below.
        let mut retired_cited: HashSet<&str> = HashSet::new();
        for rule in profile_rules() {
            let path: Vec<u32> = rule.path.iter().map(|t| tag(t)).collect();
            for iod in &rule.iods {
                assert!(
                    !crate::iod_modules(iod).is_empty(),
                    "{}: {iod} is not an IOD",
                    rule.id
                );
                if crate::locate(iod, &path).is_empty() {
                    // IHE-RO cites an attribute the bundled edition has
                    // retired: its sequence must still be in the IOD.
                    let (last, parent) = rule.path.split_last().unwrap();
                    assert!(
                        retired(last) && !crate::locate(iod, &path[..parent.len()]).is_empty(),
                        "{}: {:?} is not in {iod}",
                        rule.id,
                        rule.path
                    );
                    retired_cited.insert(last);
                }
            }
            if let Some(expr) = &rule.expr {
                let mut tags = Vec::new();
                expr_tags(expr, &mut tags);
                for t in tags {
                    assert!(
                        crate::element(tag(&t)).is_some(),
                        "{}: {t} is not a data element",
                        rule.id
                    );
                }
            }
        }
        // The three attributes RO TF-3 names that 2026c has retired and
        // taken out of the IODs.
        assert_eq!(
            retired_cited,
            HashSet::from(["(300A,0082)", "(3006,0045)", "(3006,0049)"]),
            "as rules/README.md lists them"
        );
    }

    /// One coded rule's two in-memory data sets: one where the object meets
    /// the requirement and one where it does not.
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fixture {
        /// The rule's `id`.
        rule: String,
        /// The sequences and item indices from the top-level data set to the
        /// item that holds the attribute.
        at: Vec<(String, usize)>,
        passes: Value,
        fails: Value,
    }

    const FIXTURES_JSON: &str = include_str!("profile/fixtures.json");

    #[test]
    fn every_coded_rule_passes_and_fails_its_fixtures() {
        let fixtures: Vec<Fixture> = serde_json::from_str(FIXTURES_JSON).unwrap();
        let mut seen = HashSet::new();
        for fixture in &fixtures {
            let id = fixture.rule.as_str();
            let rule = profile_rule(id).unwrap_or_else(|| panic!("{id}: no such rule"));
            assert_eq!(rule.status, ConditionStatus::Coded, "{id} is not coded");
            assert!(seen.insert(id), "{id} has more than one fixture");
            let sequences: Vec<&str> = fixture.at.iter().map(|(t, _)| t.as_str()).collect();
            assert_eq!(
                sequences,
                rule.path[..rule.path.len() - 1],
                "{id}: `at` does not follow the rule's path"
            );
            let at: Vec<(u32, usize)> = fixture.at.iter().map(|(t, i)| (tag(t), *i)).collect();
            for (which, json, expected) in [
                ("passes", &fixture.passes, true),
                ("fails", &fixture.fails, false),
            ] {
                let data = Tree::from_json(json).unwrap_or_else(|e| panic!("{id} {which}: {e}"));
                let scope = data
                    .walk(&at)
                    .unwrap_or_else(|| panic!("{id} {which}: `at` is not in the data set"));
                assert_eq!(rule.is_met(&scope), Some(expected), "{id} {which}");
            }
        }
        for rule in profile_rules() {
            if rule.status == ConditionStatus::Coded {
                assert!(
                    seen.contains(rule.id.as_str()),
                    "{} has no fixture",
                    rule.id
                );
            } else {
                assert_eq!(rule.is_met(&[]), None, "{}", rule.id);
            }
        }
    }

    #[test]
    fn a_rule_cites_its_profile_document_and_section() {
        let rule = profile_rules_for(Profile::Tppc)
            .into_iter()
            .find(|r| r.table == "RO TF-3")
            .unwrap();
        assert_eq!(
            rule.citation(),
            format!("IHE-RO TPPC · RO TF-3 § {}", rule.section)
        );
        assert_eq!(
            rule.source_url(),
            "https://www.ihe.net/uploadedFiles/Documents/Radiation_Oncology/IHE_RO_TF_Rev3-0_Vol3_FT_2025-09-05.pdf"
        );
        assert_eq!(
            ihe_ro_document_url("RO TF-1").as_deref(),
            Some(
                "https://www.ihe.net/uploadedFiles/Documents/Radiation_Oncology/IHE_RO_TF_Rev3-0_Vol1_FT_2025-09-05.pdf"
            )
        );
        assert_eq!(ihe_ro_document_url("RO TF-4"), None);
    }

    #[test]
    fn rules_are_listed_by_profile() {
        let mut total = 0;
        for profile in Profile::ALL {
            let rules = profile_rules_for(profile);
            assert!(!rules.is_empty(), "{profile:?} has no rule");
            assert!(rules.iter().all(|r| r.profile == profile));
            total += rules.len();
        }
        assert_eq!(total, profile_rules().len());
    }

    /// The sequences that hold a spatial registration's geometry: the
    /// Matrix Registration Sequence (0070,0309) of a Spatial Registration
    /// and the Deformable Registration Sequence (0064,0002) of a Deformable
    /// Spatial Registration.
    const GEOMETRY: [&str; 2] = ["(0070,0309)", "(0064,0002)"];

    /// The tags of the attributes that are only ever nested in a
    /// [`GEOMETRY`] sequence, such as Frame of Reference Transformation
    /// Matrix (3006,00C6). Attributes also found elsewhere, such as Image
    /// Orientation (Patient) in the Deformable Registration Grid Sequence,
    /// are left out.
    fn geometry_only() -> HashSet<&'static str> {
        let mut inside: HashSet<&str> = HashSet::new();
        let mut outside: HashSet<&str> = HashSet::new();
        for row in crate::modules() {
            if row.tag.is_empty() {
                continue;
            }
            if row.full_path().iter().any(|t| GEOMETRY.contains(t)) {
                inside.insert(&row.tag);
            } else {
                outside.insert(&row.tag);
            }
        }
        let only: HashSet<&str> = inside.difference(&outside).copied().collect();
        for expected in [
            "(0070,0309)",
            "(0070,030A)",
            "(3006,00C6)",
            "(0070,030C)",
            "(0064,0002)",
            "(0064,0005)",
        ] {
            assert!(only.contains(expected), "{expected}");
        }
        assert!(!only.contains("(0020,0037)"));
        only
    }

    #[test]
    fn no_rule_reads_a_registration_matrix_or_deformation() {
        // A rule's path goes through no geometry sequence, so its attribute
        // is not in one, and its expression reads no attribute that only a
        // geometry sequence holds and enters none.
        let geometry = geometry_only();
        for rule in profile_rules() {
            for t in &rule.path {
                assert!(!GEOMETRY.contains(&t.as_str()), "{}: path has {t}", rule.id);
            }
            if let Some(expr) = &rule.expr {
                let mut tags = Vec::new();
                expr_tags(expr, &mut tags);
                for t in tags {
                    assert!(!geometry.contains(t.as_str()), "{}: reads {t}", rule.id);
                }
            }
        }
        // The Registration Module's rows on the matrix are inventoried, and
        // not checkable.
        let matrix: Vec<&ProfileRule> = profile_rules_for(Profile::MmroIii)
            .into_iter()
            .filter(|r| r.summary.to_lowercase().contains("matrix"))
            .collect();
        assert!(!matrix.is_empty());
        assert!(
            matrix
                .iter()
                .all(|r| r.status == ConditionStatus::NotCheckable),
            "{:?}",
            matrix.iter().map(|r| &r.id).collect::<Vec<_>>()
        );
    }

    /// The section of `rules/README.md` on the IHE-RO rules.
    fn readme_section() -> &'static str {
        const README: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/rules/README.md"));
        let start = README
            .find("\n## IHE-RO rules\n")
            .expect("rules/README.md has a section on the IHE-RO rules");
        let rest = &README[start + 1..];
        &rest[..rest[1..].find("\n## ").map_or(rest.len(), |end| end + 1)]
    }

    /// The cells of the README section's table rows whose first cell is
    /// `first`.
    fn readme_rows(first: impl Fn(&str) -> bool) -> Vec<Vec<&'static str>> {
        readme_section()
            .lines()
            .filter_map(|line| line.strip_prefix('|')?.strip_suffix('|'))
            .map(|row| row.split('|').map(str::trim).collect::<Vec<_>>())
            .filter(|cells| first(cells[0]))
            .collect()
    }

    #[test]
    fn the_readme_pins_each_document_the_rules_cite() {
        let rows = readme_rows(|cell| cell.starts_with("RO TF-"));
        let documents: Vec<&str> = rows.iter().map(|cells| cells[0]).collect();
        assert_eq!(documents, IHE_RO_DOCUMENTS);
        for cells in &rows {
            // Document, title, revision, date, file, pages, SHA-256.
            assert_eq!(cells.len(), 7, "{cells:?}");
            assert_eq!(cells[2], "3.0 Final Text", "{cells:?}");
            assert_eq!(cells[3], "2025-09-05", "{cells:?}");
            let sha256 = cells[6].trim_matches('`');
            assert!(is_sha256(sha256), "{}: {sha256:?}", cells[0]);
        }
        // The file names and the address the rules' links use.
        let files: Vec<&str> = rows
            .iter()
            .map(|cells| cells[4].trim_matches('`'))
            .collect();
        assert_eq!(files, IHE_RO_FILES);
        assert!(readme_section().contains(&format!("`{IHE_RO_SOURCE}`")));
        for rule in profile_rules() {
            assert!(documents.contains(&rule.table()), "{}", rule.id);
        }
    }

    #[test]
    fn the_readme_counts_the_rules() {
        let counts = |rules: &[&ProfileRule]| {
            let coded = rules
                .iter()
                .filter(|r| r.status == ConditionStatus::Coded)
                .count();
            vec![
                rules.len().to_string(),
                coded.to_string(),
                (rules.len() - coded).to_string(),
            ]
        };
        let mut expected: Vec<Vec<String>> = Profile::ALL
            .iter()
            .map(|&p| {
                let mut row = vec![p.id().to_owned()];
                row.extend(counts(&profile_rules_for(p)));
                row
            })
            .collect();
        let all: Vec<&ProfileRule> = profile_rules().iter().collect();
        let mut total = vec!["Total".to_owned()];
        total.extend(counts(&all));
        expected.push(total);
        let rows = readme_rows(|cell| {
            Profile::from_id(cell.trim_matches('*')).is_some() || cell == "**Total**"
        });
        // The Counts table, not the table of sections, which also starts
        // its rows with a profile.
        let found: Vec<Vec<String>> = rows
            .iter()
            .filter(|cells| cells.len() == 4)
            .map(|cells| {
                cells
                    .iter()
                    .map(|c| c.trim_matches('*').to_owned())
                    .collect()
            })
            .collect();
        assert_eq!(
            found, expected,
            "rules/README.md: rules, coded, not checkable"
        );
    }
}
