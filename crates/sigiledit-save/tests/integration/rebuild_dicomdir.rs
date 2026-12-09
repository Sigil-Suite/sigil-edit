// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 6.5 (#566) on a real folder: a
//! patient opened from a DICOMDIR, its UIDs regenerated. Written as
//! copies, *Rebuild DICOMDIR* or not, the output holds no DICOMDIR. Saved
//! in place with *Rebuild DICOMDIR*, the DICOMDIR is written again in the
//! save's transaction, lists the new UIDs, and opens every file again.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sigiledit_dicom::{LoadMode, Value};
use sigiledit_model::{
    DuplicatePicks, FileId, JoinedUids, OpenSkipReason, Source, StdFs, UidKinds, Workspace,
};
use sigiledit_save::{JournalSpec, SaveMode, SaveOptions, StdSaveFs, execute, plan};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-rebuild-dicomdir-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn session(&self) -> PathBuf {
        self.0.join("session")
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    fn journal(&self) -> JournalSpec {
        JournalSpec {
            path: self.0.join("save-journal.json"),
            started: SystemTime::now(),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// The small session with its DICOMDIR, opened from its folder, every UID
/// of every file regenerated.
fn regenerated(dir: &TempDir) -> Workspace {
    let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
    std::fs::create_dir_all(dir.session()).unwrap();
    let index = test_corpus::dicomdir(&files, &[]);
    std::fs::write(dir.session().join("DICOMDIR"), index.bytes).unwrap();
    write_files(files, &dir.session()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.session()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(workspace.dicomdirs().len(), 1, "the DICOMDIR is open");
    let all: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
    workspace
        .regenerate_uids(
            &all,
            UidKinds::ALL,
            &DuplicatePicks::new(),
            &JoinedUids::new(),
            Source::User,
        )
        .unwrap();
    workspace
}

/// The text of `tag` in `data_set`, without padding.
fn text(data_set: &sigiledit_dicom::DataSet, tag: u32) -> String {
    match data_set.get(tag).map(|e| &e.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// Each open file's own `tag`, in load order.
fn own(workspace: &Workspace, tag: u32) -> Vec<String> {
    let mut uids: Vec<String> = workspace
        .files()
        .iter()
        .map(|open| text(&open.file.body, tag))
        .collect();
    uids.sort();
    uids
}

// @req-6.5 @integration
// Scenario: Write copies never copies a stale DICOMDIR
//   Given the patient was opened from a DICOMDIR and has UID changes pending
//   When the user writes copies, Rebuild DICOMDIR ticked
//   Then the output folder contains no DICOMDIR
#[test]
fn copies_never_hold_a_dicomdir_even_with_rebuild_chosen() {
    let dir = TempDir::new("copies");
    let workspace = regenerated(&dir);
    let dicomdir = std::fs::read(dir.session().join("DICOMDIR")).unwrap();
    let options = SaveOptions {
        mode: SaveMode::Copies,
        output_folder: Some(dir.out()),
        include_unedited: true,
        rebuild_dicomdir: true,
        ..SaveOptions::new("2026-12-08")
    };
    let plan = plan(&workspace, &options, &StdSaveFs);
    assert!(plan.generated.is_empty());
    execute(&plan, &workspace, &StdSaveFs, None).unwrap();
    let written = files_under(&dir.out());
    assert_eq!(written.len(), workspace.files().len());
    for path in written {
        let file =
            sigiledit_dicom::parse_bytes(&std::fs::read(&path).unwrap(), LoadMode::HeaderFirst)
                .unwrap();
        assert!(!sigiledit_model::open::is_dicomdir(&file), "{path:?}");
    }
    assert_eq!(
        std::fs::read(dir.session().join("DICOMDIR")).unwrap(),
        dicomdir,
        "the opened DICOMDIR is untouched"
    );
}

// @req-6.5 @integration
// Scenario: Rebuild DICOMDIR writes a DICOMDIR that matches the new UIDs
//   Given the patient was opened from a DICOMDIR and its UIDs regenerated
//   When the user saves in place with Rebuild DICOMDIR
//   Then the DICOMDIR lists the new UIDs, and opening it opens every file
#[test]
fn rebuild_dicomdir_in_place_lists_the_new_uids() {
    let dir = TempDir::new("in-place");
    let workspace = regenerated(&dir);
    let options = SaveOptions {
        rebuild_dicomdir: true,
        ..SaveOptions::new("2026-12-08")
    };
    let plan = plan(&workspace, &options, &StdSaveFs);
    assert_eq!(plan.generated.len(), 1);
    // The DICOMDIR still changes with the UIDs, and every DICOMDIR it
    // names is rebuilt, so the dialog says it will be rebuilt to match.
    let stale = plan
        .stale_dicomdirs()
        .expect("the open DICOMDIR is affected");
    assert!(
        stale
            .iter()
            .all(|path| plan.generated.iter().any(|entry| &entry.target == path)),
        "every affected DICOMDIR is rebuilt"
    );
    assert_eq!(plan.file_count(), workspace.files().len() + 1);
    let journal = dir.journal();
    execute(&plan, &workspace, &StdSaveFs, Some(&journal)).unwrap();
    assert!(!journal.path.exists(), "the journal is removed once done");
    assert!(
        plan.generated[0]
            .backup
            .as_ref()
            .is_some_and(|b| b.exists()),
        "the old DICOMDIR is backed up"
    );

    // The DICOMDIR's image records list the new SOP Instance UIDs, its
    // series records the new Series Instance UIDs.
    let bytes = std::fs::read(dir.session().join("DICOMDIR")).unwrap();
    let dicomdir = sigiledit_dicom::parse_bytes(&bytes, LoadMode::Full).unwrap();
    let Some(Value::Sequence(records)) = dicomdir.body.get(0x0004_1220).map(|e| &e.value) else {
        panic!("a record sequence");
    };
    let listed = |kind: &str, tag: u32| {
        let mut uids: Vec<String> = records
            .items
            .iter()
            .filter(|record| text(&record.data_set, 0x0004_1430) == kind)
            .map(|record| text(&record.data_set, tag))
            .collect();
        uids.sort();
        uids.dedup();
        uids
    };
    assert_eq!(
        listed("IMAGE", 0x0004_1511),
        own(&workspace, SOP_INSTANCE_UID)
    );
    let mut series = own(&workspace, SERIES_INSTANCE_UID);
    series.dedup();
    assert_eq!(listed("SERIES", SERIES_INSTANCE_UID), series);

    // Opening the DICOMDIR opens every file, with the new UIDs.
    let mut reopened = Workspace::new();
    let report = reopened.open(&[dir.session().join("DICOMDIR")], &StdFs);
    assert!(
        !report
            .skipped
            .iter()
            .any(|skipped| skipped.reason == OpenSkipReason::MissingFromDicomdir),
        "{:?}",
        report.skipped
    );
    assert_eq!(reopened.files().len(), workspace.files().len());
    assert_eq!(
        own(&reopened, SOP_INSTANCE_UID),
        own(&workspace, SOP_INSTANCE_UID)
    );
}
