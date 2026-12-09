// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 9.4 (#584), on a real folder: the dry
//! run lists every file and element a save would write, writes nothing,
//! and a save then writes exactly those files and elements, in place and
//! as copies.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sigiledit_dicom::{DataSet, Element, ElementPath, LoadMode, Value};
use sigiledit_model::{CommandKind, Edit, FileId, Location, Source, StdFs, Workspace};
use sigiledit_save::{
    Action, BACKUP_FOLDER, ChangeLog, ClashPolicy, Layout, SaveMode, SaveOptions, SavePlan,
    StdSaveFs, execute, plan, write_change_log,
};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// (0008,0050) Accession Number.
const ACCESSION_NUMBER: u32 = 0x0008_0050;
/// (0008,103E) Series Description.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;
/// (0008,1070) Operators' Name.
const OPERATORS_NAME: u32 = 0x0008_1070;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-dry-run-{test}-{}", std::process::id()));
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

    /// The app's data folder, where every save's change log is kept.
    fn data_file(&self) -> PathBuf {
        self.0.join("data").join("changelog-20261207-140200.json")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir`, with its bytes and modification time.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut files = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
        } else {
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            files.insert(path.clone(), (std::fs::read(&path).unwrap(), modified));
        }
    }
    files
}

/// The small session in the test's session folder, opened.
fn opened(dir: &TempDir) -> Workspace {
    std::fs::create_dir_all(dir.session()).unwrap();
    write_files(session(DEFAULT_SEED, &SessionSpec::SMALL), &dir.session()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.session()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    workspace
}

/// The open file at `‹folder›/‹name›` of the session.
fn id(workspace: &Workspace, dir: &TempDir, folder: &str, name: &str) -> FileId {
    let path = dir.session().join(folder).join(name);
    workspace
        .files()
        .iter()
        .find(|open| open.location == Location::Disk(path.clone()))
        .expect("the file is open")
        .id
}

/// Pending edits in three files in three folders: a value set in a CT, an
/// element deleted from the plan, and one added to a CBCT.
fn edited(dir: &TempDir) -> Workspace {
    let mut workspace = opened(dir);
    let ct = id(&workspace, dir, "ct", "ct-001.dcm");
    let rtplan = id(&workspace, dir, "rt", "rtplan-01.dcm");
    let cbct = id(&workspace, dir, "cbct-01", "cbct-001.dcm");
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                ct,
                ElementPath::top(SERIES_DESCRIPTION),
                "DRY RUN",
            )],
            Source::User,
        )
        .unwrap();
    workspace
        .apply(
            CommandKind::DeleteElement,
            vec![Edit::delete_element(
                rtplan,
                ElementPath::top(ACCESSION_NUMBER),
            )],
            Source::User,
        )
        .unwrap();
    let element = workspace
        .add_target(cbct, None)
        .unwrap()
        .new_element(OPERATORS_NAME, "PN");
    workspace
        .apply(
            CommandKind::AddElement,
            vec![Edit::InsertElement {
                file: cbct,
                path: ElementPath::top(OPERATORS_NAME),
                element,
            }],
            Source::User,
        )
        .unwrap();
    workspace
}

/// The tags whose elements differ between two files' bytes, File Meta
/// Information and body, top level.
fn differing_tags(old: &[u8], new: &[u8]) -> BTreeSet<u32> {
    let parse = |bytes: &[u8]| {
        sigiledit_dicom::parse_bytes(bytes, LoadMode::Full).expect("a whole Part 10 file")
    };
    let (old, new) = (parse(old), parse(new));
    let by_tag = |set: &DataSet| -> BTreeMap<u32, String> {
        set.elements
            .iter()
            .map(|element| (element.tag, content(element)))
            .collect()
    };
    let mut tags = BTreeSet::new();
    for (old, new) in [(&old.meta, &new.meta), (&old.body, &new.body)] {
        let (old, new) = (by_tag(old), by_tag(new));
        for tag in old.keys().chain(new.keys()) {
            if old.get(tag) != new.get(tag) {
                tags.insert(*tag);
            }
        }
    }
    tags
}

/// What an element holds, its VR and value, items and all, without where
/// it is in the file: an element after one deleted moves, unchanged.
fn content(element: &Element) -> String {
    let value = match &element.value {
        Value::Sequence(sequence) => sequence
            .items
            .iter()
            .map(|item| {
                let elements: Vec<String> = item.data_set.elements.iter().map(content).collect();
                format!("[{}]", elements.join(";"))
            })
            .collect::<Vec<_>>()
            .join(""),
        other => format!("{other:?}"),
    };
    format!("{:08X} {:?} {value}", element.tag, element.vr)
}

/// The tag a change-log row names: its *(gggg,eeee)*.
fn row_tag(tag: &str) -> u32 {
    let group = u32::from_str_radix(&tag[1..5], 16).unwrap();
    let element = u32::from_str_radix(&tag[6..10], 16).unwrap();
    (group << 16) | element
}

/// The tags the plan's change log names in the file written at `target`.
fn logged_tags(plan: &SavePlan, target: &Path) -> BTreeSet<u32> {
    let file = sigiledit_model::workspace::display_path(target);
    plan.change_log
        .iter()
        .filter(|row| row.file == file)
        .map(|row| row_tag(&row.tag))
        .collect()
}

/// Plans with `options` and shows the dry run, checking nothing on disk
/// changed.
fn dry_run(dir: &TempDir, workspace: &Workspace, options: &SaveOptions) -> SavePlan {
    let before = snapshot(&dir.0);
    let plan = plan(workspace, options, &StdSaveFs);
    let dry = plan.dry_run();
    assert!(!dry.rows.is_empty());
    assert_eq!(snapshot(&dir.0), before, "the dry run wrote nothing");
    plan
}

/// Saves `plan` and writes its change log.
fn save(dir: &TempDir, workspace: &Workspace, plan: &SavePlan) {
    assert!(plan.can_execute());
    execute(plan, workspace, &StdSaveFs, None).expect("the save is written");
    let log = ChangeLog::new(plan, "2026-12-07 14:02:00");
    write_change_log(plan, &log, Some(&dir.data_file()), &StdSaveFs).unwrap();
}

// @req-9.4 @integration
// Scenario: A dry run previews exactly what a save writes
//   Given pending edits in several files
//   When the user runs a dry run
//   Then it lists every file and element that would be written
//   And nothing on disk has changed
//   When the user then saves
//   Then the files and elements written match the dry run
#[test]
fn a_dry_run_previews_exactly_what_a_save_writes() {
    let dir = TempDir::new("in-place");
    let workspace = edited(&dir);
    let options = SaveOptions::new("2026-12-07");
    let plan = dry_run(&dir, &workspace, &options);
    let dry = plan.dry_run();

    // Every file and element that would be written.
    let rows: Vec<(&str, &str)> = dry
        .rows
        .iter()
        .map(|row| (row.file.as_str(), row.change.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("cbct-001.dcm", "Operators' Name"),
            ("ct-001.dcm", "Series Description"),
            ("rtplan-01.dcm", "Accession Number"),
            ("changelog.csv / .json", "3 rows"),
        ]
    );
    assert_eq!(
        (dry.files_written, dry.tags_changed, dry.stale_dose),
        (3, 3, 0)
    );

    let before = snapshot(&dir.session());
    save(&dir, &workspace, &plan);
    let after = snapshot(&dir.session());

    // The opened files whose bytes changed are exactly the dry run's files.
    let backups = dir.session().join(BACKUP_FOLDER);
    let changed: BTreeSet<&PathBuf> = after
        .iter()
        .filter(|(path, _)| !path.starts_with(&backups))
        .filter(|(path, (bytes, _))| before.get(*path).map(|(old, _)| old) != Some(bytes))
        .map(|(path, _)| path)
        .collect();
    let planned: BTreeSet<&PathBuf> = plan.entries.iter().map(|entry| &entry.target).collect();
    assert_eq!(changed, planned);
    // And in each, the elements that changed are those its rows name.
    for target in planned {
        assert_eq!(
            differing_tags(&before[target].0, &after[target].0),
            logged_tags(&plan, target),
            "{}",
            target.display()
        );
    }
    // Besides them, only the backups and the change log were written.
    let (csv, json) = plan.change_log_export.clone().unwrap();
    assert!(csv.starts_with(&backups) && csv.is_file() && json.is_file());
    assert!(dir.data_file().is_file());
}

// @req-9.4 @integration: the same as copies, with one name taken in the
// output folder and skipped.
#[test]
fn a_dry_run_previews_exactly_what_writing_copies_writes() {
    let dir = TempDir::new("copies");
    let workspace = edited(&dir);
    // The CT's copy is skipped: its name is taken.
    let taken = dir.out().join("ct").join("ct-001.dcm");
    std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
    std::fs::write(&taken, b"already here").unwrap();
    let mut options = SaveOptions::new("2026-12-07");
    options.mode = SaveMode::Copies;
    options.output_folder = Some(dir.out());
    options.layout = Layout::MirrorSource;
    options.clash = ClashPolicy::Skip;
    let plan = dry_run(&dir, &workspace, &options);
    let dry = plan.dry_run();

    let files: Vec<&str> = dry.rows.iter().map(|row| row.file.as_str()).collect();
    assert_eq!(
        files,
        ["cbct-001.dcm", "rtplan-01.dcm", "changelog.csv / .json"]
    );
    assert_eq!((dry.files_written, dry.tags_changed), (2, 2));
    assert_eq!(plan.skipped().count(), 1);

    let originals = snapshot(&dir.session());
    let before = snapshot(&dir.out());
    save(&dir, &workspace, &plan);
    assert_eq!(snapshot(&dir.session()), originals, "originals untouched");
    let after = snapshot(&dir.out());

    // The files written in the output folder are exactly the dry run's,
    // and the change log's export.
    let (csv, json) = plan.change_log_export.clone().unwrap();
    let written: BTreeSet<&PathBuf> = after
        .iter()
        .filter(|(path, entry)| before.get(*path) != Some(entry))
        .map(|(path, _)| path)
        .collect();
    let mut expected: BTreeSet<&PathBuf> = plan
        .entries
        .iter()
        .filter(|entry| entry.action != Action::Skip)
        .map(|entry| &entry.target)
        .collect();
    expected.extend([&csv, &json]);
    assert_eq!(written, expected);
    assert_eq!(std::fs::read(&taken).unwrap(), b"already here");

    // Each copy differs from its original in exactly the elements logged.
    for entry in plan
        .entries
        .iter()
        .filter(|entry| entry.action != Action::Skip)
    {
        let Location::Disk(source) = &entry.source else {
            panic!("on disk");
        };
        assert_eq!(
            differing_tags(&originals[source].0, &after[&entry.target].0),
            logged_tags(&plan, &entry.target),
            "{}",
            entry.target.display()
        );
    }
}
