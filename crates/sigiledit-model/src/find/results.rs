// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Searching every open file (requirement 3.7).
//!
//! [`search`] goes through the open files in load order. It lists each
//! file's rows with every sequence and item open, exactly as the tag table
//! does ([`tags::rows`]), so names, VRs and values read the same in both,
//! and keeps the rows the query matches. Private elements, and everything
//! inside them, are passed over unless *Private tags* is on.
//!
//! It reads the workspace and changes nothing: no file, and no pending
//! change.

use std::collections::HashMap;

use crate::edits::EditSource;
use crate::tags::{self, NodePath, TagExpansion, ValueKind};
use crate::tree::labels::instance_position;
use crate::tree::{PatientTree, SeriesKey, rows::counts};
use crate::workspace::{FileId, Workspace};

use super::query::{FindError, FindQuery, Matcher};

/// The modality column of a file with no Modality.
pub const NO_MODALITY: &str = "(no modality)";

/// One element that matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// The open file it is in.
    pub file: FileId,
    /// Where it is in the file.
    pub path: NodePath,
    /// Its tag, `(gggg,eeee)`.
    pub tag: String,
    /// Its keyword, as the tag table gives it.
    pub keyword: String,
    /// Its dictionary name, as the tag table gives it.
    pub name: String,
    /// Its VR, as the tag table shows it.
    pub vr: String,
    /// Its value, as the Value column shows it.
    pub value: String,
    /// How the value is drawn.
    pub value_kind: ValueKind,
    /// Whether it is a private element or inside one.
    pub private: bool,
    /// Whether it is inside a sequence.
    pub in_sequence: bool,
    /// Whether it has a pending edit.
    pub edited: bool,
}

/// What the results show of one open file, taken from the patient tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFacts {
    /// The file.
    pub file: FileId,
    /// Its place among all files in the patient tree's order.
    pub order: usize,
    /// Its file name.
    pub file_name: String,
    /// Its Modality, or [`NO_MODALITY`].
    pub modality: String,
    /// Its series.
    pub series: SeriesKey,
    /// Its series' place in the patient tree's order.
    pub series_order: usize,
    /// Its study's label, such as *Planning · 2026-10-14*.
    pub study: String,
    /// The study and the series, such as *Treatment · CBCT Fx1*.
    pub series_text: String,
    /// Its place in its series, such as *instance 1 of 88*.
    pub position: String,
}

/// What a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindResults {
    /// The query searched for.
    pub query: FindQuery,
    /// Every match, by file in load order, then in file order.
    pub matches: Vec<Match>,
    /// How many files were searched: every open file.
    pub files_searched: usize,
    /// How many patients they belong to. The *(no Patient ID)* group is not
    /// one.
    pub patients: usize,
    files: HashMap<FileId, FileFacts>,
}

impl FindResults {
    /// What the results show of `file`.
    pub fn facts(&self, file: FileId) -> Option<&FileFacts> {
        self.files.get(&file)
    }

    /// What the results show of the file match `index` is in.
    pub fn facts_of(&self, index: usize) -> Option<&FileFacts> {
        self.matches.get(index).and_then(|m| self.facts(m.file))
    }
}

/// Searches every open file of `workspace` for `query`, with the per-file
/// facts from `tree`, the patient tree of the same workspace, and the
/// *edited* state from `edits`. A query with nothing to search for finds
/// nothing; an invalid regular expression is an error.
pub fn search(
    workspace: &Workspace,
    tree: &PatientTree,
    query: &FindQuery,
    edits: &dyn EditSource,
) -> Result<FindResults, FindError> {
    let matcher = Matcher::new(query)?;
    let mut files = file_facts(tree);
    let mut matches = Vec::new();
    for open in workspace.files() {
        if !files.contains_key(&open.id) {
            // Not in the tree given: shown by its name alone.
            let order = files.len();
            files.insert(
                open.id,
                FileFacts {
                    file: open.id,
                    order,
                    file_name: open.location.file_name(),
                    modality: NO_MODALITY.to_owned(),
                    series: SeriesKey {
                        patient: crate::tree::PatientKey::NoPatientId,
                        study_uid: String::new(),
                        series_uid: String::new(),
                    },
                    series_order: usize::MAX,
                    study: String::new(),
                    series_text: String::new(),
                    position: String::new(),
                },
            );
        }
        let Some(matcher) = &matcher else {
            continue;
        };
        let mut everything = TagExpansion::new();
        everything.expand_all(&open.file);
        for row in tags::rows(&open.file, &everything, workspace.private_dictionaries()) {
            let private = row.path.levels.iter().any(|level| is_private(level.tag));
            if private && !query.private_tags {
                continue;
            }
            if !matcher.matches(&row) {
                continue;
            }
            matches.push(Match {
                file: open.id,
                in_sequence: row.path.levels.len() > 1,
                edited: edits.is_edited(open.id, &row.path),
                path: row.path,
                tag: row.tag,
                keyword: row.keyword,
                name: row.name,
                vr: row.vr,
                value: row.value,
                value_kind: row.value_kind,
                private,
            });
        }
    }
    Ok(FindResults {
        query: query.clone(),
        matches,
        files_searched: workspace.files().len(),
        patients: counts(tree, workspace).patients,
        files,
    })
}

/// Whether `tag` is in a private (odd) group.
pub(crate) fn is_private(tag: u32) -> bool {
    (tag >> 16) % 2 == 1
}

/// The facts of every file in `tree`.
fn file_facts(tree: &PatientTree) -> HashMap<FileId, FileFacts> {
    let mut files = HashMap::new();
    let mut series_order = 0;
    for patient in &tree.patients {
        for study in &patient.studies {
            for series in &study.series {
                let total = series.instances.len();
                let modality = if series.modality.is_empty() {
                    NO_MODALITY.to_owned()
                } else {
                    series.modality.clone()
                };
                for (index, instance) in series.instances.iter().enumerate() {
                    let order = files.len();
                    files.insert(
                        instance.id,
                        FileFacts {
                            file: instance.id,
                            order,
                            file_name: instance.file_name.clone(),
                            modality: modality.clone(),
                            series: series.key.clone(),
                            series_order,
                            study: study.label.clone(),
                            series_text: format!("{} · {}", study.name, series.name),
                            position: format!("instance {}", instance_position(index, total)),
                        },
                    );
                }
                series_order += 1;
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::NoEdits;
    use crate::tree::build;
    use crate::tree::tests::{files_of, workspace_of};
    use sigiledit_dicom::{LoadMode, parse_bytes};
    use test_corpus::{ACME_CREATOR, CORPUS_PATIENT, SECOND_PATIENT, tag_tree_session};

    fn query(text: &str) -> FindQuery {
        FindQuery {
            text: text.to_owned(),
            ..FindQuery::default()
        }
    }

    fn run(workspace: &Workspace, query: &FindQuery) -> FindResults {
        search(workspace, &build(workspace), query, &NoEdits).unwrap()
    }

    #[test]
    fn every_open_file_is_searched_in_load_order() {
        let first = files_of(1, &CORPUS_PATIENT);
        let second = files_of(2, &SECOND_PATIENT);
        let workspace = workspace_of(&[("p", &first), ("q", &second)]);
        let results = run(&workspace, &query("PatientName"));
        assert_eq!(results.files_searched, first.len() + second.len());
        assert_eq!(results.patients, 2);
        let files: Vec<FileId> = results.matches.iter().map(|m| m.file).collect();
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        assert_eq!(files, ids, "one PatientName per file, in load order");
        assert!(results.matches.iter().all(|m| m.tag == "(0010,0010)"));
    }

    #[test]
    fn private_elements_are_searched_only_with_private_tags() {
        let files = tag_tree_session(test_corpus::DEFAULT_SEED);
        let workspace = workspace_of(&[("p", &files)]);
        let off = run(&workspace, &query("PELVIS"));
        assert!(off.matches.iter().all(|m| !m.private));
        assert!(!off.matches.iter().any(|m| m.tag == "(0029,1001)"));
        let on = run(
            &workspace,
            &FindQuery {
                private_tags: true,
                ..query("PELVIS")
            },
        );
        let private: Vec<&Match> = on.matches.iter().filter(|m| m.private).collect();
        assert_eq!(private.len(), 1);
        assert_eq!(private[0].tag, "(0029,1001)");
        // A standard element inside a private sequence counts as private.
        let inner = run(
            &workspace,
            &FindQuery {
                private_tags: true,
                ..query("ACME01")
            },
        );
        assert_eq!(inner.matches.len(), 1);
        assert!(inner.matches[0].private && inner.matches[0].in_sequence);
        assert!(run(&workspace, &query("ACME01")).matches.is_empty());
        let creators = run(
            &workspace,
            &FindQuery {
                private_tags: true,
                ..query(ACME_CREATOR)
            },
        );
        assert!(creators.matches.iter().all(|m| m.private));
    }

    #[test]
    fn matches_inside_sequences_say_so() {
        let files = files_of(3, &CORPUS_PATIENT);
        let workspace = workspace_of(&[("p", &files)]);
        // Gantry Angle is inside the Beam Sequence's control points; ROI
        // Name inside the Structure Set ROI Sequence.
        let results = run(&workspace, &query("GantryAngle"));
        assert!(!results.matches.is_empty());
        assert!(results.matches.iter().all(|m| m.in_sequence));
        let results = run(&workspace, &query("Modality"));
        assert!(results.matches.iter().any(|m| !m.in_sequence));
    }

    #[test]
    fn each_file_has_its_series_study_and_place() {
        let files = files_of(4, &CORPUS_PATIENT);
        let workspace = workspace_of(&[("p", &files)]);
        let results = run(&workspace, &query("SeriesDescription"));
        let ct = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-002.dcm")
            .unwrap();
        let facts = results.facts(ct.id).unwrap();
        assert_eq!(facts.file_name, "ct-002.dcm");
        assert_eq!(facts.modality, "CT");
        assert_eq!(facts.series_text, "SYN1 · CT-Sim");
        assert_eq!(facts.study, "SYN1 · 2026-01-01");
        assert_eq!(facts.position, "instance 2 of 3");
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap();
        assert_eq!(results.facts(plan.id).unwrap().modality, "RTPLAN");
        assert!(results.facts(ct.id).unwrap().order < results.facts(plan.id).unwrap().order);
    }

    /// Edits made on a copy of the workspace's files: an element is edited
    /// when its value differs from the original's.
    struct FakeEdits {
        original: Workspace,
        edited: HashMap<FileId, sigiledit_dicom::DicomFile>,
    }

    impl EditSource for FakeEdits {
        fn is_edited(&self, file: FileId, path: &NodePath) -> bool {
            let (Some(open), Some(edited)) = (self.original.get(file), self.edited.get(&file))
            else {
                return false;
            };
            path.element(&open.file).map(|e| &e.value) != path.element(edited).map(|e| &e.value)
        }
    }

    #[test]
    fn an_edit_source_marks_edited_matches_and_no_edits_marks_none() {
        let files = files_of(5, &CORPUS_PATIENT);
        let workspace = workspace_of(&[("p", &files)]);
        let ct = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "ct-002.dcm")
            .unwrap();
        let mut copy = ct.file.clone();
        copy.set_value(
            &sigiledit_dicom::ElementPath::top(0x0008_103E),
            b"EDITED".to_vec(),
        )
        .expect("an edit");
        let edits = FakeEdits {
            original: workspace_of(&[("p", &files)]),
            edited: HashMap::from([(ct.id, copy)]),
        };
        let results = search(
            &workspace,
            &build(&workspace),
            &query("SeriesDescription"),
            &edits,
        )
        .unwrap();
        let edited: Vec<&Match> = results.matches.iter().filter(|m| m.edited).collect();
        assert_eq!(edited.len(), 1);
        assert_eq!(edited[0].file, ct.id);
        assert!(
            run(&workspace, &query("SeriesDescription"))
                .matches
                .iter()
                .all(|m| !m.edited)
        );
    }

    #[test]
    fn searching_changes_no_file() {
        let files = files_of(6, &CORPUS_PATIENT);
        let workspace = workspace_of(&[("p", &files)]);
        let before: Vec<sigiledit_dicom::DicomFile> =
            workspace.files().iter().map(|f| f.file.clone()).collect();
        let _ = run(&workspace, &query("PTV"));
        let after: Vec<sigiledit_dicom::DicomFile> =
            workspace.files().iter().map(|f| f.file.clone()).collect();
        assert_eq!(before, after);
        // And a parsed file still reads back the same.
        let reparsed = parse_bytes(&files[0].bytes, LoadMode::HeaderFirst).unwrap();
        assert_eq!(reparsed, after[0]);
    }

    #[test]
    fn nothing_to_search_for_finds_nothing_and_a_bad_regex_is_an_error() {
        let files = files_of(7, &CORPUS_PATIENT);
        let workspace = workspace_of(&[("p", &files)]);
        let results = run(&workspace, &query(" "));
        assert!(results.matches.is_empty());
        assert_eq!(results.files_searched, files.len());
        let error = search(
            &workspace,
            &build(&workspace),
            &FindQuery {
                regex: true,
                ..query("(")
            },
            &NoEdits,
        );
        assert!(matches!(error, Err(FindError::InvalidRegex(_))));
    }
}
