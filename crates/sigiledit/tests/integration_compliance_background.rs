// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test of requirement 13.0 on the desktop's path: files read,
//! and compliance checked, on threads of their own with
//! [`Loader::Background`], their results coming back through the event
//! loop. Every other session test reads and checks inline.
//!
//! Slint's testing backend has an event loop only once per process, so this
//! file holds one test.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, Source};
use slint::{ComponentHandle, LogicalSize, Model};

/// The small synthetic session in a folder of its own, removed when
/// dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-compliance-background-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files =
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL);
        test_corpus::write_files(files, &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the session's latest compliance results are of its workspace
/// as it is now.
fn checked(session: &Session) -> bool {
    !session.workspace().files().is_empty()
        && session
            .compliance()
            .is_some_and(|results| results.revision() == session.workspace().revision())
}

/// Runs the event loop until `session` is [`checked`]; fails after a
/// minute.
fn run_until_checked(session: &Session) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !checked(session) {
        assert!(Instant::now() < deadline, "the check never came back");
        slint::Timer::single_shot(Duration::from_millis(20), || {
            let _ = slint::quit_event_loop();
        });
        slint::run_event_loop().unwrap();
    }
}

/// The id of the open file named `name`.
fn file(session: &Session, name: &str) -> FileId {
    session
        .workspace()
        .files()
        .iter()
        .find(|f| f.location.file_name() == name)
        .unwrap()
        .id
}

/// The issue count of the CT series' pill in the patient tree.
fn ct_pill(session: &Session) -> i32 {
    session
        .window()
        .get_tree_rows()
        .iter()
        .find(|row| row.label.starts_with("CT-Sim"))
        .expect("the CT series row")
        .issues
}

/// @req-13.0 @integration: on the desktop the checks run on a thread over a
/// snapshot, opening files never waits for them, and their results come
/// back through the event loop after loading and after each change. While
/// a check runs, the series pills show no count of an older revision, and
/// the report cannot be exported from it.
#[test]
fn checks_run_in_the_background_and_come_back_after_each_change() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = TempDir::new();
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Background,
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

    // Opening returns before the files are read, let alone checked.
    session.open_paths(vec![dir.0.clone()]);
    assert!(session.workspace().files().is_empty());
    run_until_checked(&session);
    let ct = file(&session, "ct-001.dcm");
    let before = session.compliance().unwrap().file_issue_count(ct);
    let pill = ct_pill(&session);
    let window = session.window();
    window.invoke_open_compliance();
    assert!(window.get_compliance_can_export());

    // A change the checks flag: Study Date not in the DA format.
    session
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                ct,
                ElementPath::top(0x0008_0020),
                "2026-01-01",
            )],
            Source::User,
        )
        .unwrap();
    // The check runs on its thread, so the results shown are of the older
    // revision, and the pill shows no count from them.
    assert!(!checked(&session));
    assert_eq!(ct_pill(&session), 0);
    // Nor can the report be exported from those results.
    assert!(window.get_compliance_checking());
    assert!(!window.get_compliance_can_export());
    let out = dir.0.join("report");
    std::fs::create_dir_all(&out).unwrap();
    session.export_compliance_report(&out, true);
    assert_eq!(
        window.get_dictionary_error_title(),
        "The report was not exported"
    );
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    run_until_checked(&session);
    assert!(window.get_compliance_can_export());
    assert_eq!(
        session.compliance().unwrap().file_issue_count(ct),
        before + 1
    );
    assert_eq!(ct_pill(&session), pill + 1);

    // Undo checks again, and the warning goes.
    assert!(session.undo());
    assert!(!checked(&session));
    run_until_checked(&session);
    assert_eq!(session.compliance().unwrap().file_issue_count(ct), before);
    assert_eq!(ct_pill(&session), pill);
}
