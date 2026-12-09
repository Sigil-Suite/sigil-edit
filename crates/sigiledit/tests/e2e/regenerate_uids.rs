// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of Regenerate UIDs: the `@integration @smoke` scenario
//! of requirement 6.1 (#562), a smoke test that runs in the pull-request
//! gate, driven through the window on the synthetic patient written to a
//! temporary folder. Its integration twin, on the model alone, is
//! `tests/integration/regenerate_uids.rs` in `sigiledit-model`. It compares UIDs and
//! texts, never paths.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit_dicom::Value;
use sigiledit_model::{
    CommandKind, FileId, ReferenceGraph, TargetKind, Workspace, scan_references,
};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, generate};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The corpus's good files, the synthetic patient, in a folder of their
/// own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-regenerate-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let corpus = generate(DEFAULT_SEED);
        for (entry, file) in corpus.manifest.files.iter().zip(&corpus.files) {
            if entry.variant == "good" {
                let name = entry.file.rsplit('/').next().unwrap();
                std::fs::write(dir.join(name), &file.bytes).unwrap();
            }
        }
        TempDir(std::fs::canonicalize(dir).unwrap())
    }

    /// Every file in the folder with its bytes.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        files.sort();
        files
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at its minimum window, 1024 × 700, with `dir` open.
fn open(dir: &TempDir) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the window opens");
    session
        .window()
        .window()
        .set_size(LogicalSize::new(1024.0, 700.0));
    session.window().show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    session
}

fn find(window: &sigiledit::ui::AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn click(window: &sigiledit::ui::AppWindow, label: &str) {
    find(window, label).mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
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

/// @req-6.1 @integration @smoke: Regenerating UIDs keeps every reference
/// intact.
#[test]
fn smoke_regenerating_uids_keeps_every_reference_intact() {
    // Given the synthetic patient is open
    let dir = TempDir::new("intact");
    let on_disk = dir.snapshot();
    let session = open(&dir);
    let window = session.window();

    // And the reference graph has no broken links
    let (olds, scans) = {
        let workspace = session.workspace();
        assert_eq!(ReferenceGraph::build(&workspace).broken_count(), 0);
        let mut olds = Vec::new();
        for kind in TargetKind::ALL {
            for open in workspace.files() {
                let uid = own(&workspace, open.id, kind);
                if !uid.is_empty() {
                    olds.push((kind, open.id, uid));
                }
            }
        }
        let scans: Vec<_> = olds
            .iter()
            .map(|(kind, _, old)| scan_references(&workspace, *kind, old, None))
            .collect();
        assert!(scans.iter().any(|scan| !scan.hits.is_empty()));
        (olds, scans)
    };

    // When the user regenerates Study, Series, SOP Instance and Frame of
    // Reference UIDs for the patient: Regenerate UIDs… on its row, Frame
    // of Reference UID ticked, Add to pending changes
    let patient = window
        .get_tree_rows()
        .iter()
        .find(|row| row.accessible.starts_with(test_corpus::PATIENT_NAME))
        .expect("the patient's row")
        .index;
    window.invoke_tree_regenerate_uids(patient);
    slint::platform::update_timers_and_animations();
    assert!(window.get_regenerate_open());
    for (label, ticked) in [
        ("Study Instance UID", true),
        ("Series Instance UIDs", true),
        ("SOP Instance UIDs", true),
        ("Frame of Reference UID", false),
    ] {
        assert_eq!(
            find(window, label).accessible_checked(),
            Some(ticked),
            "{label}"
        );
    }
    click(window, "Frame of Reference UID");
    assert_eq!(
        find(window, "Frame of Reference UID").accessible_checked(),
        Some(true)
    );
    click(window, "Add to pending changes");
    assert!(!window.get_regenerate_open());

    let workspace = session.workspace();
    let pending = workspace.pending();
    assert_eq!(pending.len(), 1, "one command");
    assert_eq!(pending[0].kind, CommandKind::RegenerateUids);

    // Then every one of those UIDs is new and valid
    for (kind, file, old) in &olds {
        let new = own(&workspace, *file, *kind);
        assert_ne!(&new, old, "{kind:?}");
        assert!(sigiledit_standard::vr::is_uid(&new), "{new}");
    }

    // And every reference to an old UID in the loaded files now holds the
    // new UID
    for ((kind, file, old), scan) in olds.iter().zip(&scans) {
        assert!(
            scan_references(&workspace, *kind, old, None)
                .hits
                .is_empty(),
            "{kind:?} {old} is still referenced"
        );
        let new = own(&workspace, *file, *kind);
        assert_eq!(
            scan_references(&workspace, *kind, &new, None).hits,
            scan.hits
        );
    }

    // And the reference graph still has no broken links
    assert_eq!(ReferenceGraph::build(&workspace).broken_count(), 0);
    assert_eq!(dir.snapshot(), on_disk, "nothing was written");
    assert!(window.get_pending_cards().row_count() > 0);
}
