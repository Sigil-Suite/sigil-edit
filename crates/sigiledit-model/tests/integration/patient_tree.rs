// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 2.7, on a real folder: an original file
//! and an edited copy that share one SOP Instance UID are both shown in the
//! patient tree, each marked, and neither is merged, hidden or given a new
//! UID.
//!
//! The test works in a temporary folder of its own and checks that opening
//! and building the tree wrote nothing.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use sigiledit_dicom::{DataSet, Value};
use sigiledit_model::tree::rows::rows;
use sigiledit_model::{
    Expansion, RowKind, Selection, StdFs, Workspace, build_tree, duplicate_sop_uids,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, copy_at, session};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-tree-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Canonical, as the workspace's locations are.
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let path = name
            .split('/')
            .fold(self.0.clone(), |path, part| path.join(part));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut BTreeSet<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.0, &mut out);
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(data_set: &DataSet, tag: u32) -> String {
    match data_set.get(tag).map(|e| &e.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;

#[test]
fn duplicate_sop_instance_uids_are_both_shown_and_never_changed() {
    let dir = TempDir::new("duplicates");
    let files = session(DEFAULT_SEED, &SessionSpec::SMALL);
    for file in &files {
        dir.write(&format!("rt-session/{}", file.name), &file.bytes);
    }
    let plan = files.iter().find(|f| f.name == "rt/rtplan-01.dcm").unwrap();
    // The edited copy, saved elsewhere in the same folder.
    let copy = copy_at(plan, "exports/old");
    dir.write(&copy.name, &copy.bytes);
    let before = dir.snapshot();

    let mut workspace = Workspace::new();
    // The original first, then the copy.
    let report = workspace.open(
        &[dir.path().join("rt-session"), dir.path().join("exports")],
        &StdFs,
    );
    assert_eq!(report.opened, files.len() + 1);
    let tree = build_tree(&workspace);
    let duplicates = duplicate_sop_uids(&workspace);
    let rows = rows(
        &tree,
        &Expansion::new(),
        &Selection::None,
        &duplicates,
        &HashSet::new(),
    );

    // Both files are instances of the one RT Plan series, both on screen,
    // each marked; only the later one shows where it is.
    let marked: Vec<_> = rows
        .iter()
        .filter(|row| row.kind == RowKind::Instance && row.label == "rtplan-01.dcm")
        .collect();
    assert_eq!(marked.len(), 2, "{rows:#?}");
    assert!(marked.iter().all(|row| row.same_uid));
    let locations: Vec<&str> = marked.iter().map(|row| row.location.as_str()).collect();
    // Shown with the platform's separator.
    let exports_old = Path::new("exports").join("old").display().to_string();
    assert_eq!(locations, ["", exports_old.as_str()]);
    let series = tree
        .series()
        .find(|series| series.modality == "RTPLAN")
        .unwrap();
    assert_eq!(series.label, "RTPLAN · PLAN01");
    assert_eq!(series.instances.len(), 2);

    // Neither file is given a new UID: both keep the original's.
    let original_uid = {
        let parsed =
            sigiledit_dicom::parse_bytes(&plan.bytes, sigiledit_dicom::LoadMode::HeaderFirst)
                .unwrap();
        text(&parsed.body, SOP_INSTANCE_UID)
    };
    let uids: HashMap<String, String> = workspace
        .files()
        .iter()
        .filter(|open| duplicates.contains_key(&open.id))
        .map(|open| {
            (
                // `/` whatever the platform, to compare with one string.
                open.location.relative_to(dir.path()).replace('\\', "/"),
                text(&open.file.body, SOP_INSTANCE_UID),
            )
        })
        .collect();
    assert_eq!(uids.len(), 2);
    assert!(uids.values().all(|uid| *uid == original_uid), "{uids:?}");
    assert_eq!(
        uids.keys().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "exports/old/rtplan-01.dcm".to_owned(),
            "rt-session/rt/rtplan-01.dcm".to_owned(),
        ])
    );

    // Nothing was written.
    assert_eq!(dir.snapshot(), before, "opening wrote to disk");
}
