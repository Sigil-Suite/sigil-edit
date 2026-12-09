// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 6.1 (#562), on the synthetic patient
//! written to a real folder: regenerating Study, Series, SOP Instance and
//! Frame of Reference UIDs for the patient keeps every reference intact, as
//! one command, and writes nothing. Its `@smoke` twin, driven through the
//! window, is `smoke_regenerating_uids_keeps_every_reference_intact` in the
//! app's end-to-end tests (`tests/e2e/regenerate_uids.rs`).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sigiledit_dicom::Value;
use sigiledit_model::{
    CommandKind, DuplicatePicks, FileId, JoinedUids, ReferenceGraph, ReferenceIndex, Source, StdFs,
    TargetKind, UidKinds, Workspace, scan_references,
};
use sigiledit_standard::vr::is_uid;
use test_corpus::{DEFAULT_SEED, generate};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-regenerate-uids-{test}-{}",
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

/// The synthetic patient's good files, opened from a folder of their own.
fn open_patient(test: &str) -> (TempDir, Workspace) {
    let dir = TempDir::new(test);
    let corpus = generate(DEFAULT_SEED);
    for (entry, file) in corpus.manifest.files.iter().zip(&corpus.files) {
        if entry.variant == "good" {
            let name = entry.file.rsplit('/').next().unwrap();
            std::fs::write(dir.path().join(name), &file.bytes).unwrap();
        }
    }
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    (dir, workspace)
}

/// The own UID of `kind` of `file`, without padding; empty when absent.
fn own(workspace: &Workspace, file: FileId, kind: TargetKind) -> String {
    match workspace
        .get(file)
        .unwrap()
        .file
        .body
        .get(kind.own_tag())
        .map(|e| &e.value)
    {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

// @req-6.1 @integration @smoke
// Scenario: Regenerating UIDs keeps every reference intact
#[test]
fn regenerating_uids_keeps_every_reference_intact() {
    // Given the synthetic patient is open
    let (dir, mut workspace) = open_patient("intact");
    let before_disk = dir.snapshot();
    let files: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();

    // And the reference graph has no broken links
    assert_eq!(ReferenceGraph::build(&workspace).broken_count(), 0);
    // Each old UID, of each kind, with the references to it.
    let mut olds: Vec<(TargetKind, FileId, String)> = Vec::new();
    for kind in TargetKind::ALL {
        for &file in &files {
            let uid = own(&workspace, file, kind);
            if !uid.is_empty() {
                olds.push((kind, file, uid));
            }
        }
    }
    let mut references = HashMap::new();
    for (kind, _, old) in &olds {
        references
            .entry((*kind, old.clone()))
            .or_insert_with(|| scan_references(&workspace, *kind, old, None));
    }
    assert!(references.values().any(|scan| !scan.hits.is_empty()));
    assert!(references.values().all(|scan| !scan.ambiguous()));

    // When the user regenerates Study, Series, SOP Instance and Frame of
    // Reference UIDs for the patient
    let started = Instant::now();
    let command = workspace
        .regenerate_uids(
            &files,
            UidKinds::ALL,
            &DuplicatePicks::new(),
            &JoinedUids::new(),
            Source::User,
        )
        .unwrap()
        .clone();
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "regenerating the patient took {:?}",
        started.elapsed()
    );
    assert_eq!(command.kind, CommandKind::RegenerateUids);
    assert_eq!(workspace.pending().len(), 1);

    // Then every one of those UIDs is new and valid
    let index = ReferenceIndex::build(&workspace);
    let mut new_of: HashMap<(TargetKind, String), String> = HashMap::new();
    for (kind, file, old) in &olds {
        let new = own(&workspace, *file, *kind);
        assert_ne!(&new, old, "{kind:?} of {file:?}");
        assert!(is_uid(&new), "{new}");
        // And no file still holds an old UID as its own
        assert_eq!(
            index.resolve(*kind, old),
            sigiledit_model::Resolved::Missing,
            "{kind:?} {old}"
        );
        new_of.insert((*kind, old.clone()), new);
    }

    // And every reference to an old UID in the loaded files now holds the
    // new UID
    for ((kind, old), scan) in &references {
        let new = &new_of[&(*kind, old.clone())];
        assert!(
            scan_references(&workspace, *kind, old, None)
                .hits
                .is_empty(),
            "{kind:?} {old} still referenced"
        );
        let now = scan_references(&workspace, *kind, new, None);
        assert_eq!(now.hits, scan.hits, "{kind:?} {old}");
    }

    // And the reference graph still has no broken links
    assert_eq!(ReferenceGraph::build(&workspace).broken_count(), 0);
    assert_eq!(dir.snapshot(), before_disk, "nothing was written");
}

/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;

/// The text of `tag` at the top level of `file`'s body, without padding.
fn top_text(workspace: &Workspace, file: FileId, tag: u32) -> String {
    match workspace
        .get(file)
        .unwrap()
        .file
        .body
        .get(tag)
        .map(|e| &e.value)
    {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// The loaded files of `modality`, in load order.
fn of_modality(workspace: &Workspace, modality: &str) -> Vec<FileId> {
    workspace
        .files()
        .iter()
        .map(|f| f.id)
        .filter(|&f| top_text(workspace, f, MODALITY) == modality)
        .collect()
}

/// Frame of Reference UIDs alone.
const FRAME: UidKinds = UidKinds {
    study: false,
    series: false,
    sop: false,
    frame: true,
};

// @req-6.5 @integration
// Scenario: Regenerating a CT's Frame of Reference leaves the RT Dose that
// shares it, and every reference, on the old frame by default, or takes
// them along when the box is ticked
#[test]
fn regenerating_a_shared_frame_moves_the_dose_or_leaves_the_references() {
    // Given the synthetic patient is open, its CT, structure set and dose
    // on one Frame of Reference
    let (_dir, workspace) = open_patient("shared-frame");
    let cts = of_modality(&workspace, "CT");
    let dose = of_modality(&workspace, "RTDOSE")[0];
    let set = of_modality(&workspace, "RTSTRUCT")[0];
    assert!(!cts.is_empty());
    let frame = own(&workspace, cts[0], TargetKind::FrameOfReference);
    assert_eq!(own(&workspace, dose, TargetKind::FrameOfReference), frame);
    let before = scan_references(&workspace, TargetKind::FrameOfReference, &frame, None);
    assert!(
        before.hits.iter().any(|hit| hit.file == set),
        "the structure set references the CT's frame"
    );

    // And the CT series is the set: the dose holds its frame from outside
    let shared = workspace.shared_uids(&cts);
    let entry = shared
        .iter()
        .find(|s| s.kind == TargetKind::FrameOfReference)
        .expect("the frame is shared outside the CT");
    assert_eq!(entry.old_uid, frame);
    assert!(entry.others.contains(&dose));
    assert_eq!(
        entry.option_text(),
        sigiledit_model::share_option_text(TargetKind::FrameOfReference, entry.others.len())
    );
    assert!(
        entry.option_text().contains("Frame of Reference UID"),
        "{}",
        entry.option_text()
    );

    // When the CT's Frame of Reference is regenerated with the box ticked
    let mut ticked = workspace.clone();
    let joined = JoinedUids::from([(TargetKind::FrameOfReference, frame.clone())]);
    ticked
        .regenerate_uids(&cts, FRAME, &DuplicatePicks::new(), &joined, Source::User)
        .unwrap();
    // Then the dose moves with the CT, every reference follows, and no file
    // keeps the old frame
    let new = own(&ticked, cts[0], TargetKind::FrameOfReference);
    assert_ne!(new, frame);
    assert_eq!(own(&ticked, dose, TargetKind::FrameOfReference), new);
    assert_eq!(
        ReferenceIndex::build(&ticked).resolve(TargetKind::FrameOfReference, &frame),
        sigiledit_model::Resolved::Missing
    );
    assert!(
        scan_references(&ticked, TargetKind::FrameOfReference, &frame, None)
            .hits
            .is_empty()
    );
    assert_eq!(
        scan_references(&ticked, TargetKind::FrameOfReference, &new, None).hits,
        before.hits
    );
    assert_eq!(ReferenceGraph::build(&ticked).broken_count(), 0);

    // When it is regenerated with the box unticked, the default
    let mut unticked = workspace.clone();
    unticked
        .regenerate_uids(
            &cts,
            FRAME,
            &DuplicatePicks::new(),
            &JoinedUids::new(),
            Source::User,
        )
        .unwrap();
    // Then only the CT gets a new frame, the dose and every reference stay
    // on the old one, and the note says so
    let new = own(&unticked, cts[0], TargetKind::FrameOfReference);
    assert_ne!(new, frame);
    assert_eq!(own(&unticked, dose, TargetKind::FrameOfReference), frame);
    assert_eq!(
        scan_references(&unticked, TargetKind::FrameOfReference, &frame, None).hits,
        before.hits
    );
    assert_eq!(entry.references, before.hits.len());
    assert_eq!(
        entry.kept_note(),
        sigiledit_model::kept_uid_note(
            TargetKind::FrameOfReference,
            entry.others.len(),
            before.hits.len()
        )
    );
}
