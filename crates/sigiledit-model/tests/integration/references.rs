// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 5.4 and 6.3, on the synthetic patient
//! written to a real folder: the reference graph links CT, RTSTRUCT, RTPLAN,
//! RTDOSE and REG as their references say, grouped by Frame of Reference;
//! with the RTSTRUCT not loaded the plan's link to it is broken; and with
//! the planning CT not loaded the broken-reference check lists the RTSTRUCT
//! with each missing CT instance.
//!
//! The broken cases leave files out of the folder. Each test works in a
//! temporary folder of its own and checks that nothing was written to it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sigiledit_model::{
    MissingTarget, NodeKind, ObjectId, ReferenceGraph, ReferenceIndex, StdFs, TargetKind, Workspace,
};
use test_corpus::{DEFAULT_SEED, Entry, ObjectKind, generate};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-references-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        let mut out = BTreeSet::new();
        for entry in std::fs::read_dir(&self.0).unwrap() {
            let path = entry.unwrap().path();
            out.insert((path.clone(), std::fs::read(&path).unwrap()));
        }
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The good files of the corpus, as the manifest lists them.
fn good() -> Vec<(Entry, Vec<u8>)> {
    let corpus = generate(DEFAULT_SEED);
    corpus
        .manifest
        .files
        .into_iter()
        .zip(corpus.files)
        .filter(|(entry, _)| entry.variant == "good")
        .map(|(entry, file)| (entry, file.bytes))
        .collect()
}

/// The synthetic patient's good files, but those of the kinds in `leave_out`,
/// opened from a folder of their own; with what the folder held, and the
/// manifest entries of every good file.
fn open_patient(test: &str, leave_out: &[ObjectKind]) -> (TempDir, Workspace, Vec<Entry>) {
    let dir = TempDir::new(test);
    let files = good();
    for (entry, bytes) in &files {
        if !leave_out.contains(&entry.object) {
            let name = entry.file.rsplit('/').next().unwrap();
            std::fs::write(dir.path().join(name), bytes).unwrap();
        }
    }
    let before = dir.snapshot();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(dir.snapshot(), before, "opening wrote nothing");
    (
        dir,
        workspace,
        files.into_iter().map(|(entry, _)| entry).collect(),
    )
}

/// The manifest entries of `kind`.
fn entries(entries: &[Entry], kind: ObjectKind) -> Vec<&Entry> {
    entries.iter().filter(|e| e.object == kind).collect()
}

/// The one manifest entry of `kind`.
fn entry(all: &[Entry], kind: ObjectKind) -> &Entry {
    let found = entries(all, kind);
    assert_eq!(found.len(), 1, "{kind:?}");
    found[0]
}

/// The graph node whose files have the SOP Instance UID `uid`.
fn node_with(graph: &ReferenceGraph, workspace: &Workspace, uid: &str) -> usize {
    graph
        .nodes
        .iter()
        .position(|node| {
            node.files.iter().any(|&id| {
                let file = &workspace.get(id).unwrap().file;
                sop_instance_uid(file) == uid
            })
        })
        .unwrap_or_else(|| panic!("a node holding {uid}"))
}

fn sop_instance_uid(file: &sigiledit_dicom::DicomFile) -> String {
    match file.body.get(0x0008_0018).map(|e| &e.value) {
        Some(sigiledit_dicom::Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// The node of `kind`'s first good file.
fn node_of(
    graph: &ReferenceGraph,
    workspace: &Workspace,
    all: &[Entry],
    kind: ObjectKind,
) -> usize {
    node_with(graph, workspace, &entries(all, kind)[0].sop_instance_uid)
}

// @req-5.4 @integration: CT, RTSTRUCT, RTPLAN, RTDOSE and REG appear linked
// as their references say, and objects are grouped by Frame of Reference.
#[test]
fn the_reference_graph_links_the_patient_as_its_references_say() {
    let (_dir, workspace, all) = open_patient("whole", &[]);
    let graph = ReferenceGraph::build(&workspace);
    let node = |kind| node_of(&graph, &workspace, &all, kind);
    let (ct, mr, enhanced_mr, pet, nm) = (
        node(ObjectKind::Ct),
        node(ObjectKind::Mr),
        node(ObjectKind::EnhancedMr),
        node(ObjectKind::Pet),
        node(ObjectKind::Nm),
    );
    let (rtstruct, rtplan, rtdose, reg) = (
        node(ObjectKind::RtStruct),
        node(ObjectKind::RtPlan),
        node(ObjectKind::RtDose),
        node(ObjectKind::Reg),
    );

    // One node per image series and per RT object, and no missing node.
    assert_eq!(graph.nodes.len(), 9);
    assert_eq!(
        graph.nodes[ct].kind,
        NodeKind::ImageSeries {
            modality: "CT".to_owned(),
            instances: entries(&all, ObjectKind::Ct).len(),
        }
    );
    assert_eq!(graph.nodes[rtstruct].kind, NodeKind::StructureSet);
    assert_eq!(graph.nodes[rtplan].kind, NodeKind::Plan);
    assert_eq!(graph.nodes[rtdose].kind, NodeKind::Dose);
    assert_eq!(graph.nodes[reg].kind, NodeKind::Registration);

    // RTSTRUCT → CT series, RTPLAN → RTSTRUCT, RTDOSE → RTPLAN. The REG's
    // references are all Frames of Reference, which only group.
    let edges: BTreeSet<(usize, usize, bool)> = graph
        .edges
        .iter()
        .map(|edge| (edge.from, edge.to, edge.broken))
        .collect();
    assert_eq!(
        edges,
        BTreeSet::from([
            (rtstruct, ct, false),
            (rtplan, rtstruct, false),
            (rtdose, rtplan, false),
        ])
    );
    // The REG registers the MR's Frame of Reference to the CT's.
    let frame = |kind| entries(&all, kind)[0].frame_of_reference_uid.clone();
    assert_eq!(
        graph.nodes[reg].registered,
        [
            frame(ObjectKind::Ct).unwrap(),
            frame(ObjectKind::Mr).unwrap()
        ]
    );

    // Grouped by Frame of Reference: the CT's, the MR's and the PET's, then
    // the plan, which has none.
    let groups: Vec<(Option<String>, BTreeSet<usize>)> = graph
        .groups
        .iter()
        .map(|g| (g.uid.clone(), g.nodes.iter().copied().collect()))
        .collect();
    assert_eq!(
        groups,
        [
            (
                frame(ObjectKind::Ct),
                BTreeSet::from([ct, rtstruct, rtdose, reg])
            ),
            (frame(ObjectKind::Mr), BTreeSet::from([mr, enhanced_mr])),
            (frame(ObjectKind::Pet), BTreeSet::from([pet, nm])),
            (None, BTreeSet::from([rtplan])),
        ]
    );
    assert_eq!(frame(ObjectKind::Nm), frame(ObjectKind::Pet));

    // Nothing is broken.
    assert_eq!(graph.broken_count(), 0);
    assert!(graph.nodes.iter().all(|n| !n.broken));
    assert!(
        ReferenceIndex::build(&workspace)
            .broken(&workspace)
            .is_empty()
    );
}

// @req-5.4 @integration: with the RTSTRUCT the plan references not loaded,
// the plan's link to it is broken.
#[test]
fn without_the_structure_set_the_plans_link_to_it_is_broken() {
    let (_dir, workspace, all) = open_patient("no-rtstruct", &[ObjectKind::RtStruct]);
    let graph = ReferenceGraph::build(&workspace);
    let rtplan = node_of(&graph, &workspace, &all, ObjectKind::RtPlan);
    let rtstruct = entry(&all, ObjectKind::RtStruct);

    let from_plan: Vec<_> = graph.edges.iter().filter(|e| e.from == rtplan).collect();
    assert_eq!(from_plan.len(), 1);
    assert!(from_plan[0].broken);
    assert_eq!(
        graph.nodes[from_plan[0].to].kind,
        NodeKind::Missing(MissingTarget {
            kind: TargetKind::SopInstance,
            uid: rtstruct.sop_instance_uid.clone(),
            class: Some(rtstruct.sop_class_uid.clone()),
        })
    );
    assert!(graph.nodes[rtplan].broken);
    // The dose's link to the plan is still whole.
    let rtdose = node_of(&graph, &workspace, &all, ObjectKind::RtDose);
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.from == rtdose && e.to == rtplan && !e.broken)
    );
    assert!(!graph.nodes[rtdose].broken);
    assert_eq!(graph.broken_count(), 1);
}

// @req-6.3 @integration: with the planning CT not loaded, the
// broken-reference check lists the RTSTRUCT with each CT instance that is
// missing.
#[test]
fn without_the_planning_ct_the_check_lists_the_structure_set_and_each_missing_ct_instance() {
    let (_dir, workspace, all) = open_patient("no-ct", &[ObjectKind::Ct]);
    let broken = ReferenceIndex::build(&workspace).broken(&workspace);

    let rtstruct = entry(&all, ObjectKind::RtStruct);
    let rtstruct_id = workspace
        .files()
        .iter()
        .find(|f| sop_instance_uid(&f.file) == rtstruct.sop_instance_uid)
        .unwrap()
        .id;
    assert_eq!(broken.len(), 1, "{broken:#?}");
    assert_eq!(broken[0].object, ObjectId::File(rtstruct_id));

    let cts = entries(&all, ObjectKind::Ct);
    let ct_class = cts[0].sop_class_uid.clone();
    let mut expected = vec![MissingTarget {
        kind: TargetKind::Series,
        uid: cts[0].series_instance_uid.clone(),
        class: None,
    }];
    expected.extend(cts.iter().map(|ct| MissingTarget {
        kind: TargetKind::SopInstance,
        uid: ct.sop_instance_uid.clone(),
        class: Some(ct_class.clone()),
    }));
    assert_eq!(broken[0].missing, expected);
    assert_eq!(cts.len(), 3);

    // The graph counts the same.
    let graph = ReferenceGraph::build(&workspace);
    assert_eq!(graph.broken, broken);
    assert_eq!(graph.broken_count(), 4);
}

// @req-5.4 @integration (bug 1058): with two patients open, each patient's
// objects are grouped apart, and a missing target is drawn in the group of
// the object that references it, in that object's patient. The second
// patient's structure set is left out, so its plan's link is broken.
#[test]
fn two_patients_are_grouped_apart_and_a_missing_target_stays_with_its_patient() {
    let dir = TempDir::new("two-patients");
    let first = test_corpus::session(DEFAULT_SEED, &test_corpus::SessionSpec::SMALL);
    let second = test_corpus::patient_session(
        21,
        &test_corpus::SessionSpec::SMALL,
        &test_corpus::SECOND_PATIENT,
    )
    .into_iter()
    .filter(|file| !file.name.contains("rtstruct"))
    .collect::<Vec<_>>();
    test_corpus::write_files(first, &dir.path().join("first")).unwrap();
    test_corpus::write_files(second, &dir.path().join("second")).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(
        &[dir.path().join("first"), dir.path().join("second")],
        &StdFs,
    );
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let graph = ReferenceGraph::build(&workspace);

    let patients = graph.patients();
    assert_eq!(patients.len(), 2, "{patients:?}");
    for group in &graph.groups {
        for &node in group.nodes.iter().chain(&group.missing) {
            assert_eq!(graph.nodes[node].patient, group.patient, "node {node}");
            assert_eq!(graph.nodes[node].frame_of_reference, group.uid);
        }
    }
    // Every node is in exactly one group.
    let mut placed: Vec<usize> = graph
        .groups
        .iter()
        .flat_map(|g| g.nodes.iter().chain(&g.missing).copied())
        .collect();
    placed.sort_unstable();
    assert_eq!(placed, (0..graph.nodes.len()).collect::<Vec<_>>());
    // Each drawn arrow stays within its patient, and the missing structure
    // set is the second patient's.
    assert!(
        graph
            .edges_within_patients()
            .all(|e| graph.nodes[e.from].patient == graph.nodes[e.to].patient)
    );
    let missing: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| node.object.is_none())
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(&missing[0].patient, patients[1]);
    assert_eq!(graph.broken_count_of(patients[0]), 0);
    assert_eq!(graph.broken_count_of(patients[1]), 1);
    assert_eq!(graph.broken_count(), 1);
}
