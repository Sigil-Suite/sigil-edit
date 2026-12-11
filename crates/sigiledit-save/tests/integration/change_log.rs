// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 9.5 (#585), on a real folder: every
//! save writes a change log with one row per changed tag, and exports it
//! as CSV and JSON beside the save when asked.

use std::path::{Path, PathBuf};

use sigiledit_dicom::ElementPath;
use sigiledit_model::workspace::display_path;
use sigiledit_model::{CommandKind, Edit, FileId, Location, Source, StdFs, Workspace};
use sigiledit_save::{
    CSV_HEADER, ChangeLog, ChangeLogRow, SaveMode, SaveOptions, SavePlan, StdSaveFs, execute, plan,
    write_change_log,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;
/// (0008,0050) Accession Number.
const ACCESSION_NUMBER: u32 = 0x0008_0050;
/// (0008,103E) Series Description.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-change-log-{test}-{}",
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

    /// Where the app keeps this save's change log.
    fn data_file(&self) -> PathBuf {
        self.0.join("data").join("changelog-20261207-140200.json")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The synthetic patient, opened, with edits in two CTs: Series
/// Description set by the user against a warning, Institution Name set in
/// both by an agent's `bulk_edit` tool, and Accession Number deleted from
/// the second.
fn edited(dir: &TempDir) -> (Workspace, [FileId; 2]) {
    std::fs::create_dir_all(dir.session()).unwrap();
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), &dir.session()).unwrap();
    let mut workspace = Workspace::new();
    workspace.open(&[dir.session()], &StdFs);
    let id = |name: &str| {
        let path = dir.session().join("ct").join(name);
        workspace
            .files()
            .iter()
            .find(|open| open.location == Location::Disk(path.clone()))
            .expect("the CT is open")
            .id
    };
    let ids = [id("ct-001.dcm"), id("ct-002.dcm")];
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::SetValue {
                file: ids[0],
                path: ElementPath::top(SERIES_DESCRIPTION),
                value: b"LOGGED".to_vec(),
                overridden: true,
            }],
            Source::User,
        )
        .unwrap();
    workspace
        .apply(
            CommandKind::BulkEdit,
            ids.iter()
                .map(|&file| Edit::set_value(file, ElementPath::top(INSTITUTION_NAME), "AGENT"))
                .collect(),
            Source::Agent,
        )
        .unwrap();
    workspace.name_tool_of_last("bulk_edit");
    workspace
        .apply(
            CommandKind::DeleteElement,
            vec![Edit::delete_element(
                ids[1],
                ElementPath::top(ACCESSION_NUMBER),
            )],
            Source::User,
        )
        .unwrap();
    (workspace, ids)
}

/// Saves with `options` and writes the change log, as the app does.
fn save(dir: &TempDir, workspace: &Workspace, options: &SaveOptions) -> SavePlan {
    let plan = plan(workspace, options, &StdSaveFs);
    assert!(plan.can_execute(), "{:?}", plan.copies_blocked());
    execute(&plan, workspace, &StdSaveFs, None).expect("the save is written");
    let log = ChangeLog::new(&plan, "2026-12-07 14:02:00");
    write_change_log(&plan, &log, Some(&dir.data_file()), &StdSaveFs).unwrap();
    plan
}

fn read_log(path: &Path) -> ChangeLog {
    ChangeLog::from_json(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The columns of a row: file, tag, old, new, source, action, override,
/// tool.
fn columns(row: &ChangeLogRow) -> [String; 8] {
    [
        row.file.clone(),
        row.tag.clone(),
        row.old.clone(),
        row.new.clone(),
        row.source.clone(),
        row.action.clone(),
        if row.overridden { "yes" } else { "no" }.to_owned(),
        row.tool.clone(),
    ]
}

/// The rows the edits of [`edited`] give, each file at `files`.
fn expected(files: [&Path; 2]) -> Vec<[String; 8]> {
    let [ct1, ct2] = files.map(display_path);
    let s = |text: &str| text.to_owned();
    vec![
        [
            ct1.clone(),
            s("(0008,103E) Series Description"),
            s("CT-Sim"),
            s("LOGGED"),
            s("You"),
            s("edit"),
            s("yes"),
            s(""),
        ],
        [
            ct1,
            s("(0008,0080) Institution Name"),
            s("SYNTHETIC"),
            s("AGENT"),
            s("Agent"),
            s("bulk edit"),
            s("no"),
            s("bulk_edit"),
        ],
        [
            ct2.clone(),
            s("(0008,0080) Institution Name"),
            s("SYNTHETIC"),
            s("AGENT"),
            s("Agent"),
            s("bulk edit"),
            s("no"),
            s("bulk_edit"),
        ],
        [
            ct2,
            s("(0008,0050) Accession Number"),
            // As pending changes shows an empty value.
            s("(empty)"),
            // Deleted: no new value.
            s(""),
            s("You"),
            s("delete"),
            s("no"),
            s(""),
        ],
    ]
}

/// The CSV's rows, the header first.
fn csv_rows(path: &Path) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap();
    // A minimal reader for the quoting the export uses.
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut fields = Vec::new();
        let mut field = String::new();
        let mut quoted = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, quoted) {
                ('"', true) if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                ('"', _) => quoted = !quoted,
                (',', false) => fields.push(std::mem::take(&mut field)),
                (c, _) => field.push(c),
            }
        }
        fields.push(field);
        rows.push(fields);
    }
    rows
}

// @req-9.5 @integration
// Scenario: Every save writes a change log
//   When the user saves edits
//   Then a change log lists file, tag, old value and new value for each change
//   And it can be exported as CSV and as JSON
#[test]
fn every_save_writes_a_change_log() {
    let dir = TempDir::new("in-place");
    let (workspace, ids) = edited(&dir);
    let files: Vec<PathBuf> = ids
        .iter()
        .map(|id| match &workspace.get(*id).unwrap().location {
            Location::Disk(path) => path.clone(),
            Location::ZipEntry { .. } => panic!("on disk"),
        })
        .collect();
    let plan = save(&dir, &workspace, &SaveOptions::new("2026-12-07"));

    // The log kept in the data folder: one row per change.
    let log = read_log(&dir.data_file());
    assert_eq!(log.mode, "in place");
    assert_eq!(log.saved, "2026-12-07 14:02:00");
    let rows: Vec<[String; 8]> = log.rows.iter().map(columns).collect();
    assert_eq!(rows, expected([&files[0], &files[1]]));
    assert!(log.rows.iter().any(|row| row.source == "Agent"));

    // Exported as CSV and JSON in the save's backup folder.
    let backups = plan.backup_folder.clone().unwrap();
    let csv = backups.join("changelog.csv");
    let json = backups.join("changelog.json");
    assert_eq!(read_log(&json), log);
    let csv = csv_rows(&csv);
    assert_eq!(csv[0], CSV_HEADER);
    assert_eq!(
        csv[1..],
        rows.iter().map(|row| row.to_vec()).collect::<Vec<_>>()
    );
}

// @req-9.5 @integration: as copies, the log names the copies and is
// exported to the output folder.
#[test]
fn writing_copies_exports_the_change_log_to_the_output_folder() {
    let dir = TempDir::new("copies");
    let (workspace, _) = edited(&dir);
    let mut options = SaveOptions::new("2026-12-07");
    options.mode = SaveMode::Copies;
    options.output_folder = Some(dir.out());
    let plan = save(&dir, &workspace, &options);
    let log = read_log(&dir.data_file());
    assert_eq!(log.mode, "copies");
    let copies: Vec<&PathBuf> = plan.entries.iter().map(|entry| &entry.target).collect();
    let rows: Vec<[String; 8]> = log.rows.iter().map(columns).collect();
    assert_eq!(rows, expected([copies[0], copies[1]]));
    assert_eq!(read_log(&dir.out().join("changelog.json")), log);
    assert!(dir.out().join("changelog.csv").is_file());
}

// @req-9.5 @integration: unticked, nothing is exported, and the log is
// still kept.
#[test]
fn unticked_the_log_is_kept_and_not_exported() {
    let dir = TempDir::new("unticked");
    let (workspace, _) = edited(&dir);
    let mut options = SaveOptions::new("2026-12-07");
    options.export_change_log = false;
    let plan = save(&dir, &workspace, &options);
    assert_eq!(plan.change_log_export, None);
    assert_eq!(read_log(&dir.data_file()).rows.len(), 4);
    let backups = plan.backup_folder.clone().unwrap();
    assert!(!backups.join("changelog.csv").exists());
    assert!(!backups.join("changelog.json").exists());
}

// @req-12.8 @integration
// Scenario: The change log records agent edits
//   Given a save that contained one user edit and one agent edit
//   Then the change log marks the agent edit as from an agent and names the
//   tool that made it
#[test]
fn the_change_log_records_agent_edits() {
    let dir = TempDir::new("agent");
    std::fs::create_dir_all(dir.session()).unwrap();
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), &dir.session()).unwrap();
    let mut workspace = Workspace::new();
    workspace.open(&[dir.session()], &StdFs);
    let ct = dir.session().join("ct").join("ct-001.dcm");
    let id = workspace
        .files()
        .iter()
        .find(|open| open.location == Location::Disk(ct.clone()))
        .expect("the CT is open")
        .id;
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                id,
                ElementPath::top(SERIES_DESCRIPTION),
                "BY USER",
            )],
            Source::User,
        )
        .unwrap();
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                id,
                ElementPath::top(INSTITUTION_NAME),
                "BY AGENT",
            )],
            Source::Agent,
        )
        .unwrap();
    workspace.name_tool_of_last("set_element");
    let plan = save(&dir, &workspace, &SaveOptions::new("2026-12-07"));

    let log = read_log(&dir.data_file());
    let marks: Vec<(&str, &str, &str)> = log
        .rows
        .iter()
        .map(|row| (row.new.as_str(), row.source.as_str(), row.tool.as_str()))
        .collect();
    assert_eq!(
        marks,
        [("BY USER", "You", ""), ("BY AGENT", "Agent", "set_element")]
    );
    let csv = csv_rows(&plan.backup_folder.clone().unwrap().join("changelog.csv"));
    assert_eq!(csv[0].last().map(String::as_str), Some("Tool"));
    assert_eq!(csv[1][4..], ["You", "edit", "no", ""]);
    assert_eq!(csv[2][4..], ["Agent", "edit", "no", "set_element"]);
}
