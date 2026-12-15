// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Tools › Check References… (requirement 6.3): a dialog listing every
//! open object whose references point at files that are not open, from
//! [`sigiledit_model::ReferenceGraph::broken`].
//!
//! - **Summary:** *N objects with broken references*, or *No broken
//!   references*.
//! - **Rows:** each broken object, named as its box in the reference graph
//!   is ([`crate::reference_graph::node_texts`]), and under it one row per
//!   target it misses: the whole UID, then *instance* or *series*, with the
//!   modality its Referenced SOP Class gives when known.
//!
//! The files are read as the workspace holds them, pending edits included.
//! Nothing is written or changed.

use slint::{ModelRc, VecModel};

use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{MissingTarget, PatientTree, ReferenceGraph, TargetKind, Workspace};

use crate::reference_graph::node_texts;
use crate::ui::CheckReferenceRow;

/// The summary with nothing broken.
pub const NONE_BROKEN: &str = "No broken references";

/// The summary: *No broken references*, *1 object with broken references*
/// or *N objects with broken references*.
pub fn summary_text(objects: usize) -> String {
    if objects == 0 {
        NONE_BROKEN.to_owned()
    } else {
        count_text(
            objects,
            "object with broken references",
            "objects with broken references",
        )
    }
}

/// What a missing target is: *instance* or *series*, then * · <modality>*
/// when its Referenced SOP Class names one.
pub fn target_kind_text(target: &MissingTarget) -> String {
    let kind = match target.kind {
        TargetKind::SopInstance => "instance",
        TargetKind::Series => "series",
        TargetKind::Study => "study",
        TargetKind::FrameOfReference => "frame of reference",
    };
    let modality = target
        .class
        .as_deref()
        .and_then(sigiledit_standard::sop_class)
        .map(|class| class.modality.as_str())
        .filter(|modality| !modality.is_empty());
    match modality {
        Some(modality) => format!("{kind} · {modality}"),
        None => kind.to_owned(),
    }
}

/// The dialog's rows for `graph`: each broken object, then its missing
/// targets, naming objects from `tree`.
pub fn rows(graph: &ReferenceGraph, tree: &PatientTree) -> Vec<CheckReferenceRow> {
    let mut rows = Vec::new();
    for broken in &graph.broken {
        let (title, line) = match graph.node_of(&broken.object) {
            Some(node) => {
                let texts = node_texts(graph, node, tree);
                (texts.title, texts.line)
            }
            None => (String::new(), String::new()),
        };
        rows.push(CheckReferenceRow {
            target: false,
            accessible: format!(
                "{title}, {line}, {}",
                count_text(broken.missing.len(), "missing target", "missing targets")
            )
            .into(),
            title: title.into(),
            line: line.into(),
            uid: "".into(),
            kind: "".into(),
        });
        for missing in &broken.missing {
            let kind = target_kind_text(missing);
            rows.push(CheckReferenceRow {
                target: true,
                title: "".into(),
                line: "".into(),
                accessible: format!("Missing {kind} {}", missing.uid).into(),
                uid: missing.uid.clone().into(),
                kind: kind.into(),
            });
        }
    }
    rows
}

/// The dialog's state: its rows, one model for the window's life,
/// refilled, and its summary.
pub struct CheckReferencesState {
    model: std::rc::Rc<VecModel<CheckReferenceRow>>,
    summary: String,
}

impl Default for CheckReferencesState {
    fn default() -> Self {
        CheckReferencesState {
            model: std::rc::Rc::new(VecModel::default()),
            summary: NONE_BROKEN.to_owned(),
        }
    }
}

impl CheckReferencesState {
    /// No rows.
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows, for the window.
    pub fn model(&self) -> ModelRc<CheckReferenceRow> {
        ModelRc::from(self.model.clone())
    }

    /// The summary line.
    pub fn summary(&self) -> &str {
        &self.summary
    }

    /// Checks `workspace`'s open files as they are now.
    pub fn refresh(&mut self, workspace: &Workspace, tree: &PatientTree) {
        let graph = ReferenceGraph::build(workspace);
        self.summary = summary_text(graph.broken.len());
        self.model.set_vec(rows(&graph, tree));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::{BrokenObject, FileId, GraphNode, NodeKind, ObjectId};

    #[test]
    fn the_summary_counts_objects_or_says_none_are_broken() {
        assert_eq!(summary_text(0), "No broken references");
        assert_eq!(summary_text(1), "1 object with broken references");
        assert_eq!(summary_text(3), "3 objects with broken references");
    }

    #[test]
    fn a_target_reads_as_its_kind_and_modality() {
        let target = |kind, class: Option<&str>| MissingTarget {
            kind,
            uid: "1.2".to_owned(),
            class: class.map(str::to_owned),
        };
        assert_eq!(
            target_kind_text(&target(
                TargetKind::SopInstance,
                Some("1.2.840.10008.5.1.4.1.1.2")
            )),
            "instance · CT"
        );
        assert_eq!(
            target_kind_text(&target(TargetKind::SopInstance, None)),
            "instance"
        );
        assert_eq!(
            target_kind_text(&target(TargetKind::Series, None)),
            "series"
        );
        assert_eq!(
            target_kind_text(&target(TargetKind::SopInstance, Some("9.9"))),
            "instance"
        );
    }

    #[test]
    fn each_broken_object_is_listed_with_its_missing_targets() {
        let missing = vec![
            MissingTarget {
                kind: TargetKind::Series,
                uid: "1.0".to_owned(),
                class: None,
            },
            MissingTarget {
                kind: TargetKind::SopInstance,
                uid: "1.1".to_owned(),
                class: Some("1.2.840.10008.5.1.4.1.1.2".to_owned()),
            },
        ];
        let graph = ReferenceGraph {
            nodes: vec![GraphNode {
                object: Some(ObjectId::File(FileId(4))),
                kind: NodeKind::StructureSet,
                files: vec![FileId(4)],
                detail: "1 structure".to_owned(),
                registered: Vec::new(),
                frame_of_reference: None,
                patient: sigiledit_model::PatientKey::NoPatientId,
                broken: true,
            }],
            broken: vec![BrokenObject {
                object: ObjectId::File(FileId(4)),
                missing,
            }],
            ..ReferenceGraph::default()
        };
        let rows = rows(&graph, &PatientTree::default());
        let read: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.target,
                    row.title.to_string(),
                    row.line.to_string(),
                    row.uid.to_string(),
                    row.kind.to_string(),
                )
            })
            .collect();
        let s = str::to_owned;
        assert_eq!(
            read,
            [
                (false, s("RTSTRUCT"), s("1 structure"), s(""), s("")),
                (true, s(""), s(""), s("1.0"), s("series")),
                (true, s(""), s(""), s("1.1"), s("instance · CT")),
            ]
        );
        assert_eq!(
            rows[0].accessible,
            "RTSTRUCT, 1 structure, 2 missing targets"
        );
        assert_eq!(rows[2].accessible, "Missing instance · CT 1.1");
        // Nothing broken: no rows.
        let empty = super::rows(&ReferenceGraph::default(), &PatientTree::default());
        assert!(empty.is_empty());
    }
}
