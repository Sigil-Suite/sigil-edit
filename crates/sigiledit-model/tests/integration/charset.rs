// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 8.5 (#578), on a real folder: a value
//! the file's Specific Character Set cannot hold is blocked with the offer
//! of *Switch file to UTF-8 (ISO_IR 192)*, and the switch is one explicit
//! pending command after which existing text reads the same and the value
//! can be committed.

use std::path::{Path, PathBuf};

use sigiledit_model::tags::{self, TagExpansion};
use sigiledit_model::validate::Validity;
use sigiledit_model::{
    CommandKind, ElementPath, FileId, Location, NodePath, PathStep, Source, StdFs, Workspace,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0010,0010) Patient's Name.
const PATIENTS_NAME: &str = "(0010,0010)";
/// A Japanese name, which ISO_IR 100 (Latin-1) cannot hold.
const JAPANESE_NAME: &str = "山田^太郎";

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-charset-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The synthetic patient (the SMALL session), opened from a folder of its
/// own, and its plan, whose Specific Character Set is ISO_IR 100.
fn opened(test: &str) -> (TempDir, Workspace, FileId) {
    let dir = TempDir::new(test);
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), dir.path()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let plan = workspace
        .files()
        .iter()
        .find(|f| f.location.file_name() == "rtplan-01.dcm")
        .expect("rtplan-01.dcm is open")
        .id;
    (dir, workspace, plan)
}

/// Every row of `file`, every sequence and item open, as (where, value):
/// where is the row's tags and items, so rows keep their key when an
/// element is added before them.
fn every_row(workspace: &Workspace, file: FileId) -> Vec<(String, String)> {
    let open = workspace.get(file).unwrap();
    let mut expansion = TagExpansion::new();
    expansion.expand_all(&open.file);
    tags::rows(&open.file, &expansion, workspace.private_dictionaries())
        .into_iter()
        .map(|row| {
            let at: Vec<String> = row
                .path
                .levels
                .iter()
                .map(|level| match level.item {
                    Some(item) => format!("{:08X}[{item}]", level.tag),
                    None => format!("{:08X}", level.tag),
                })
                .collect();
            (format!("{:?} {}", row.path.part, at.join(" ")), row.value)
        })
        .collect()
}

/// The top-level row of `tag` in `file`, as the user selects it.
fn row(workspace: &Workspace, file: FileId, tag: &str) -> NodePath {
    let open = workspace.get(file).unwrap();
    tags::rows(
        &open.file,
        &TagExpansion::new(),
        workspace.private_dictionaries(),
    )
    .into_iter()
    .find(|row| row.tag == tag)
    .unwrap_or_else(|| panic!("a {tag} row"))
    .path
}

/// Sets the element at `path` of `file` to `text`, encoded in the file's
/// character set, and keeps it as Save would: the history is cleared.
fn saved_text(workspace: &mut Workspace, file: FileId, path: ElementPath, text: &str) {
    let charset = sigiledit_model::text::charset_of(&workspace.get(file).unwrap().file);
    let bytes = charset.encode("LO", text).unwrap();
    workspace
        .apply(
            CommandKind::SetValue,
            vec![sigiledit_model::Edit::set_value(file, path, bytes)],
            Source::User,
        )
        .unwrap();
    workspace.clear_history();
}

// @req-8.5 @integration
// Scenario: Characters the file's character set cannot hold are blocked
//   Given a file whose Specific Character Set is ISO_IR 100
//   When the user types a Japanese name into Patient Name
//   Then the value is blocked
//   And SigilEdit offers "Switch file to UTF-8 (ISO_IR 192)"
#[test]
fn characters_the_files_character_set_cannot_hold_are_blocked() {
    let (_dir, workspace, plan) = opened("blocked");
    let target = workspace
        .edit_target(plan, &row(&workspace, plan, PATIENTS_NAME))
        .expect("Patient's Name can be edited");
    assert_eq!(target.charset.name(), "ISO_IR 100");

    let Validity::Blocked(blocked) = target.check(JAPANESE_NAME) else {
        panic!("{JAPANESE_NAME} is blocked in ISO_IR 100");
    };
    assert!(blocked.charset);
    assert!(!blocked.overridable, "no Write invalid value anyway");
    assert!(blocked.reason.contains("ISO_IR 100"), "{}", blocked.reason);
    assert!(blocked.reason.contains('山'), "{}", blocked.reason);
    assert!(target.offers_switch(JAPANESE_NAME));
    assert!(workspace.can_switch_to_utf8(plan));

    // Neither staged as it is nor written anyway.
    assert!(target.stage(JAPANESE_NAME, false).is_err());
    assert!(target.stage(JAPANESE_NAME, true).is_err());
    assert!(workspace.pending().is_empty());
}

// @req-8.5 @integration
// Scenario: Switching to UTF-8 is an explicit command
//   Given the block from the previous scenario
//   When the user runs "Switch file to UTF-8 (ISO_IR 192)"
//   Then Specific Character Set (0008,0005) is ISO_IR 192 and existing text
//     reads the same
//   And the command is listed in pending changes
//   And the Japanese name can now be committed
#[test]
fn switching_to_utf8_is_an_explicit_command() {
    let (_dir, mut workspace, plan) = opened("switch");
    // Latin-1 text at the top level and in an item, as saved.
    saved_text(
        &mut workspace,
        plan,
        ElementPath::top(0x0008_0080),
        "Klinik Zürich",
    );
    saved_text(
        &mut workspace,
        plan,
        ElementPath::nested(
            vec![PathStep {
                sequence: 0x300A_00B0,
                item: 0,
            }],
            0x300A_00C2,
        ),
        "Bögen 1",
    );
    let Location::Disk(plan_path) = workspace.get(plan).unwrap().location.clone() else {
        panic!("the plan is a file on disk");
    };
    let on_disk = std::fs::read(&plan_path).unwrap();
    let before = every_row(&workspace, plan);
    assert!(before.iter().any(|(_, value)| value == "Klinik Zürich"));
    assert!(before.iter().any(|(_, value)| value == "Bögen 1"));

    // The block from the previous scenario.
    let name = row(&workspace, plan, PATIENTS_NAME);
    let target = workspace.edit_target(plan, &name).unwrap();
    assert!(target.offers_switch(JAPANESE_NAME));

    let command = workspace
        .switch_to_utf8(plan, Source::User)
        .unwrap()
        .clone();
    assert_eq!(command.kind, CommandKind::SwitchToUtf8);

    // (0008,0005) is ISO_IR 192, and every other row reads the same.
    let after = every_row(&workspace, plan);
    assert_eq!(after.len(), before.len());
    for ((at, old), (at_after, new)) in before.iter().zip(&after) {
        assert_eq!(at, at_after);
        if at == "Body 00080005" {
            assert_eq!(old, "ISO_IR 100");
            assert_eq!(new, "ISO_IR 192");
        } else {
            assert_eq!(old, new, "{at}");
        }
    }

    // One entry in pending changes, named so.
    let pending = workspace.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, CommandKind::SwitchToUtf8);
    assert_eq!(pending[0].description.title, "Switch to UTF-8 (ISO_IR 192)");

    // The Japanese name can now be committed.
    let target = workspace.edit_target(plan, &name).unwrap();
    assert!(target.check(JAPANESE_NAME).is_valid());
    let edit = target.stage(JAPANESE_NAME, false).unwrap();
    workspace
        .apply(CommandKind::SetValue, vec![edit], Source::User)
        .unwrap();
    assert_eq!(workspace.pending().len(), 2);
    let names = every_row(&workspace, plan);
    assert!(names.iter().any(|(_, value)| value == JAPANESE_NAME));

    // Nothing is written until the user saves.
    assert_eq!(std::fs::read(&plan_path).unwrap(), on_disk);
}
