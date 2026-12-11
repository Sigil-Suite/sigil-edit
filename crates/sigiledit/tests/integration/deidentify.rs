// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of de-identification on the synthetic patient written
//! to a temporary folder:
//!
//! - requirement 7.7, optional UID regeneration: the `@integration`
//!   scenario of #573, through the De-identify dialog's `prepare`; the
//!   copies stay in memory. It compares UIDs, never paths.
//! - requirements 7.5, never in place, and 7.3, the change report: the
//!   `@integration` scenarios of #571 and #569, through the dialog's
//!   primary button (`DeidentifyState::start_run`) and the run
//!   (`sigiledit::deid_run::run`), writing to the disk. They compare names
//!   and bytes, and build every path from its parts.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use sigiledit::deid_run::{RunInput, RunOutcome, run};
use sigiledit::deidentify::{DeidentifyState, Request, copies_workspace, current_patient, prepare};
use sigiledit_dicom::{DicomFile, LoadMode, Value, parse_bytes};
use sigiledit_model::{
    DeidOptions, ReferenceGraph, StdFs, TargetKind, Workspace, build_tree, scan_references,
};
use sigiledit_save::{DeidReport, SaveFs, StdSaveFs};
use test_corpus::{DEFAULT_SEED, PATIENT_ID, PATIENT_NAME, generate};

/// The corpus's good files, the synthetic patient, in a folder of their
/// own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-deidentify-{test}-{}",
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
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The own UID of `kind` of `file`, without padding; empty when absent.
fn own(file: &DicomFile, kind: TargetKind) -> String {
    match file.body.get(kind.own_tag()).map(|e| &e.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// @req-7.7 @integration: Optional UID regeneration follows references.
#[test]
fn optional_uid_regeneration_follows_references() {
    // Given the synthetic patient is open
    let dir = TempDir::new("regenerate");
    let mut workspace = Workspace::new();
    workspace.open(std::slice::from_ref(&dir.0), &StdFs);
    assert!(workspace.files().len() > 1);
    assert_eq!(ReferenceGraph::build(&workspace).broken_count(), 0);
    let originals: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();

    // When the user de-identifies with Regenerate UIDs ticked
    let request = Request {
        files: workspace.files().iter().map(|f| f.id).collect(),
        options: DeidOptions {
            regenerate_uids: true,
            ..DeidOptions::default()
        },
        offset: -42,
        typed: Default::default(),
    };
    let prepared = prepare(&workspace, &request).expect("the options are valid");
    assert_eq!(prepared.files.len(), originals.len());

    // Then every UID the option covers is new in the output
    let mut olds: HashSet<(TargetKind, String)> = HashSet::new();
    for kind in TargetKind::ALL {
        for (id, copy) in &prepared.files {
            let original = &workspace.get(*id).unwrap().file;
            let old = own(original, kind);
            if old.is_empty() {
                continue;
            }
            let new = own(copy, kind);
            assert_ne!(new, old, "{kind:?}");
            assert!(sigiledit_standard::vr::is_uid(&new), "{new}");
            olds.insert((kind, old));
        }
    }
    assert!(!olds.is_empty());

    // And every reference between the output files uses the new UIDs
    let output = copies_workspace(prepared.files.iter().map(|(_, f)| f.clone()).collect());
    for (kind, old) in &olds {
        for any in TargetKind::ALL {
            assert!(
                scan_references(&output, any, old, None).hits.is_empty(),
                "a reference to an old {kind:?} UID is left"
            );
        }
    }

    // And the output's reference graph has no broken links
    let graph = ReferenceGraph::build(&output);
    assert!(!graph.edges.is_empty(), "the output still references");
    assert_eq!(graph.broken_count(), 0);

    // The loaded files are as they were.
    let now: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
    assert_eq!(now, originals);
}

/// The synthetic patient's good files in a folder named after the patient,
/// `SYNTHETIC^CORPUS SYN-CORPUS-0001`, in a temporary folder that also
/// holds the app's data folder `data` and is where the output folder `out`
/// goes. Removed when dropped.
struct PatientDir(PathBuf);

impl PatientDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-deid-run-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let source = dir.join(Self::source_name());
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let corpus = generate(DEFAULT_SEED);
        for (entry, file) in corpus.manifest.files.iter().zip(&corpus.files) {
            if entry.variant == "good" {
                let name = entry.file.rsplit('/').next().unwrap();
                std::fs::write(source.join(name), &file.bytes).unwrap();
            }
        }
        PatientDir(std::fs::canonicalize(dir).unwrap())
    }

    /// The source folder's name: the patient's name and ID.
    fn source_name() -> String {
        format!("{PATIENT_NAME} {PATIENT_ID}")
    }

    fn source(&self) -> PathBuf {
        self.0.join(Self::source_name())
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }
}

impl Drop for PatientDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir`, with its bytes, sorted by path.
fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

/// The names in the folder `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The patient open, and what the De-identify dialog's primary button
/// gives for the whole patient with `options` and `offset`, written to
/// `out`, the report kept in `data`.
fn start(dir: &PatientDir, options: DeidOptions, offset: Option<&str>) -> (Workspace, RunInput) {
    let mut workspace = Workspace::new();
    workspace.open(&[dir.source()], &StdFs);
    let tree = build_tree(&workspace);
    let mut state = DeidentifyState::new();
    let patient = current_patient(&tree, None).expect("the synthetic patient");
    state.open(patient, None, &workspace, &tree, None);
    for (index, option) in sigiledit::deidentify::OFFERED.iter().enumerate() {
        state.set_option(index, options.is_on(*option));
    }
    state.set_regenerate(options.regenerate_uids);
    if let Some(offset) = offset {
        let row = state
            .rows()
            .iter()
            .position(|row| *row == sigiledit::deidentify::RowKind::Offset)
            .unwrap();
        state.set_value(row, offset);
    }
    state.set_output_folder(dir.out());
    state.update(&workspace);
    let input = state
        .start_run(&workspace, Some(&dir.data()))
        .expect("the run starts");
    (workspace, input)
}

/// The original values no output may hold: each file's Patient's Name,
/// Patient ID, own instance UIDs, dates and descriptions, and with `parts`
/// each part of a name. (A part alone is checked in names only: the
/// synthetic name's *CORPUS* is also in the corpus generator's
/// Implementation Version Name, which is no patient's.)
fn original_values(workspace: &Workspace, parts: bool) -> Vec<String> {
    let mut values: HashSet<String> = HashSet::new();
    for open in workspace.files() {
        for tag in [
            0x0010_0010, // Patient's Name
            0x0010_0020, // Patient ID
            0x0008_0018, // SOP Instance UID
            0x0020_000D, // Study Instance UID
            0x0020_000E, // Series Instance UID
            0x0020_0052, // Frame of Reference UID
            0x0008_0020, // Study Date
            0x0010_0030, // Patient's Birth Date
            0x0008_1030, // Study Description
            0x0008_103E, // Series Description
        ] {
            if let Some(Value::Bytes(bytes)) = open.file.body.get(tag).map(|e| &e.value) {
                let value = String::from_utf8_lossy(bytes)
                    .trim_matches(|c| c == '\0' || c == ' ')
                    .to_owned();
                if value.len() >= 4 {
                    if parts {
                        values.extend(value.split('^').filter(|p| p.len() >= 4).map(str::to_owned));
                    }
                    values.insert(value);
                }
            }
        }
    }
    let mut values: Vec<String> = values.into_iter().collect();
    values.sort();
    values
}

/// Whether `haystack` holds `needle`.
fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

/// @req-7.5 @integration @smoke: De-identification never changes the
/// originals. (The smoke test of this scenario is
/// `smoke_de_identification_never_changes_the_originals` in the end-to-end
/// tier.)
#[test]
fn de_identification_never_changes_the_originals() {
    // Given the synthetic patient is open
    let dir = PatientDir::new("originals");
    // Given checksums of every original file: their bytes, which a checksum
    // is made from
    let before = files_under(&dir.source());
    assert!(before.len() > 1);

    // When the user runs de-identification to an output folder
    let (_, input) = start(&dir, DeidOptions::default(), None);
    let outcome = run(input, &StdSaveFs, &AtomicBool::new(false)).expect("written");
    assert_eq!(outcome.written, before.len());

    // Then every original file has the same checksum as before
    assert_eq!(files_under(&dir.source()), before);

    // And the dialog offered no in-place option
    let dialog = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("ui")
            .join("de-identify.slint"),
    )
    .unwrap()
    .to_lowercase();
    let texts: Vec<&str> = dialog
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .collect();
    assert!(texts.contains(&"before you export"));
    for text in texts {
        assert!(
            !text.contains("in place") && !text.contains("in-place") && !text.contains("overwrite"),
            "{text}"
        );
    }
    assert!(sigiledit::deidentify::COPIES_NOTE.contains("copies"));
}

/// @req-7.5 @integration: Output layout does not leak identifiers.
#[test]
fn output_layout_does_not_leak_identifiers() {
    // Given the synthetic patient is open, its source folder named after
    // the patient
    let dir = PatientDir::new("layout");
    assert!(
        dir.source()
            .ends_with(format!("{PATIENT_NAME} {PATIENT_ID}"))
    );

    // When the user runs de-identification
    let (workspace, input) = start(&dir, DeidOptions::default(), None);
    let outcome = run(input, &StdSaveFs, &AtomicBool::new(false)).expect("written");

    // Then the output is laid out as Patient/Study/Series with
    // de-identified folder names
    let copies = files_under(&dir.out());
    assert_eq!(copies.len(), outcome.written);
    for (path, _) in &copies {
        let parts: Vec<String> = path
            .strip_prefix(dir.out())
            .unwrap()
            .iter()
            .map(|part| part.to_string_lossy().into_owned())
            .collect();
        assert_eq!(parts.len(), 4, "{parts:?}");
        assert_eq!(parts[0], sigiledit_save::DEID_PATIENT_FOLDER, "{parts:?}");
        assert!(parts[1].starts_with("Study "), "{parts:?}");
        assert!(parts[2].starts_with("Series "), "{parts:?}");
        assert!(parts[3].ends_with(".dcm"), "{parts:?}");
    }

    // And no folder or file name contains an original name, ID or UID that
    // was replaced
    let names_written: Vec<String> = copies
        .iter()
        .flat_map(|(path, _)| {
            path.strip_prefix(dir.out())
                .unwrap()
                .iter()
                .map(|part| part.to_string_lossy().to_lowercase())
                .collect::<Vec<_>>()
        })
        .collect();
    for value in original_values(&workspace, true) {
        let value = value.to_lowercase();
        assert!(
            !names_written.iter().any(|name| name.contains(&value)),
            "{value} is in a name"
        );
    }
    assert!(!names_written.iter().any(|name| name.contains("synthetic")));

    // And no backup files are in the output folder
    for name in &names_written {
        for left in [
            ".sigiledit-backups",
            "changelog",
            "dicomdir",
            "sigiledit-tmp",
        ] {
            assert!(!name.contains(left), "{name}");
        }
    }
    assert!(
        !names(&dir.out())
            .iter()
            .any(|name| name.ends_with("-report.json"))
    );
}

/// @req-7.3 @integration: A change report lists everything altered.
#[test]
fn a_change_report_lists_everything_altered() {
    // Background: the synthetic patient is open
    let dir = PatientDir::new("report");

    // When de-identification finishes
    let options = DeidOptions {
        retain_longitudinal_modified_dates: true,
        regenerate_uids: true,
        ..DeidOptions::default()
    };
    let (workspace, input) = start(&dir, options, Some("-42 days"));
    let originals: Vec<DicomFile> = input.files.iter().map(|f| f.file.clone()).collect();
    let outcome: RunOutcome = run(input, &StdSaveFs, &AtomicBool::new(false)).expect("written");

    // Then a report lists, per file, every tag that was removed, replaced or
    // emptied (and shifted), beside the output folder, not in it
    assert_eq!(outcome.report_json, dir.0.join("out-report.json"));
    assert_eq!(outcome.report_csv, dir.0.join("out-report.csv"));
    let json = std::fs::read_to_string(&outcome.report_json).unwrap();
    let report: DeidReport = serde_json::from_str(&json).unwrap();
    assert_eq!(report.files.len(), originals.len());
    assert_eq!(report.statement, sigiledit_model::NO_GUARANTEE);
    let actions: HashSet<&str> = report
        .files
        .iter()
        .flat_map(|file| file.changes.iter().map(|row| row.action.as_str()))
        .collect();
    for action in ["removed", "replaced", "emptied", "shifted", "new UID"] {
        assert!(actions.contains(action), "{action}: {actions:?}");
    }
    for file in &report.files {
        let path = file
            .file
            .split('/')
            .fold(dir.out(), |path, part| path.join(part));
        assert!(path.is_file(), "{}", file.file);
        let copy = parse_bytes(&std::fs::read(&path).unwrap(), LoadMode::Full).unwrap();
        // Patient's Name is in every file, and always altered.
        assert!(
            file.changes
                .iter()
                .any(|row| row.tag == "(0010,0010) Patient's Name"),
            "{}",
            file.file
        );
        assert!(
            copy.body
                .get(0x0010_0010)
                .is_some_and(|e| e.value != Value::Bytes(PATIENT_NAME.into()))
        );
    }
    let csv = std::fs::read_to_string(&outcome.report_csv).unwrap();
    assert!(csv.starts_with("File,Tag,Action"));
    assert_eq!(
        csv.lines().last(),
        Some(format!("{},,", sigiledit_model::NO_GUARANTEE).as_str())
    );

    // And the report does not contain the old values; nor do the copies,
    // the names, or anything in the app's data folder
    let kept = outcome.kept.expect("a copy in the data folder");
    assert_eq!(kept.parent(), Some(dir.data().as_path()));
    let mut scanned: Vec<(PathBuf, Vec<u8>)> = files_under(&dir.out());
    scanned.extend(files_under(&dir.data()));
    scanned.push((outcome.report_json.clone(), json.into_bytes()));
    scanned.push((outcome.report_csv.clone(), csv.into_bytes()));
    let values = original_values(&workspace, false);
    assert!(values.iter().any(|v| v == PATIENT_ID));
    for (path, bytes) in &scanned {
        let name = path.to_string_lossy();
        for value in &values {
            assert!(!holds(bytes, value), "{value} in {name}");
            let relative = path.strip_prefix(&dir.0).unwrap().to_string_lossy();
            assert!(
                !relative.contains(value.as_str()),
                "{value} in the name {relative}"
            );
        }
    }
}

/// A disk that fails the last rename of a run: the change report's, after
/// the copies are in the output folder.
struct FailingReport {
    swaps: std::cell::Cell<usize>,
    fail_at: usize,
}

impl SaveFs for FailingReport {
    fn stamp(&self, path: &Path) -> io::Result<sigiledit_model::FileStamp> {
        StdSaveFs.stamp(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        StdSaveFs.list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        StdSaveFs.exists(path)
    }
    fn open_source(&self, path: &Path) -> io::Result<Box<dyn sigiledit_dicom::ReadSeek>> {
        StdSaveFs.open_source(path)
    }
    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn io::Write) -> Result<(), sigiledit_dicom::WriteError>,
    ) -> Result<(), sigiledit_dicom::WriteError> {
        StdSaveFs.write_temp(temp, write)
    }
    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        StdSaveFs.create_dir_all(dir)
    }
    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdSaveFs.copy_backup(from, to)
    }
    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
        let at = self.swaps.get();
        self.swaps.set(at + 1);
        if at == self.fail_at {
            return Err(io::Error::other("the disk is full"));
        }
        StdSaveFs.swap(temp, target)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        StdSaveFs.remove_file(path)
    }
    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        StdSaveFs.remove_dir(dir)
    }
    fn read_back(&self, path: &Path) -> io::Result<Box<dyn io::Read>> {
        StdSaveFs.read_back(path)
    }
    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        StdSaveFs.write_journal(path, bytes)
    }
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        StdSaveFs.write_private(path, bytes)
    }
    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        StdSaveFs.write_new(path, bytes)
    }
    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        StdSaveFs.read_journal(path)
    }
    fn remove_journal(&self, path: &Path) -> io::Result<()> {
        StdSaveFs.remove_journal(path)
    }
}

/// @req-7.5 @integration: a run that fails, here when its report is put in
/// place after the copies were moved in, or when the first copy is moved,
/// leaves no output folder and no report, and the originals as they were.
#[test]
fn a_run_that_fails_leaves_no_output_and_no_report() {
    let dir = PatientDir::new("atomic");
    let before = files_under(&dir.source());
    let (_, input) = start(&dir, DeidOptions::default(), None);
    let copies = input.files.len();
    // One swap per copy, then the report's two.
    for fail_at in [copies + 1, copies, 0] {
        let disk = FailingReport {
            swaps: std::cell::Cell::new(0),
            fail_at,
        };
        let error = run(input.clone(), &disk, &AtomicBool::new(false)).unwrap_err();
        assert!(
            error.reason.contains("the disk is full"),
            "{}",
            error.reason
        );
        assert_eq!(
            names(&dir.0),
            ["SYNTHETIC^CORPUS SYN-CORPUS-0001", "data"],
            "{fail_at}: {}",
            error.reason
        );
        assert!(names(&dir.data()).is_empty(), "no report kept");
        assert_eq!(files_under(&dir.source()), before);
    }
}
