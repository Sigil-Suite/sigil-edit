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
        per_patient: Vec::new(),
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
        assert_eq!(parts[0], "ANON-0001", "the pseudonym: {parts:?}");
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

    // And the report lists each original instance UID once, with the new
    // UID of its copy
    let new_uids: HashSet<String> = files_under(&dir.out())
        .iter()
        .map(|(_, bytes)| {
            let copy = parse_bytes(bytes, LoadMode::Full).unwrap();
            own(&copy, TargetKind::SopInstance)
        })
        .collect();
    for original in &originals {
        let old = own(original, TargetKind::SopInstance);
        let listed: Vec<_> = report.uids.iter().filter(|uid| uid.old == old).collect();
        assert_eq!(listed.len(), 1, "{old}");
        assert!(new_uids.contains(&listed[0].new), "{old}");
    }

    // And, but for its list of UIDs, the report does not contain the old
    // values; nor do the copies, the names, or anything in the app's data
    // folder
    let kept = outcome.kept.expect("a copy in the data folder");
    assert_eq!(kept.parent(), Some(dir.data().as_path()));
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), json);
    let without_uids = DeidReport {
        uids: Vec::new(),
        ..report
    };
    let mut scanned: Vec<(PathBuf, Vec<u8>)> = files_under(&dir.out());
    scanned.extend(
        files_under(&dir.data())
            .into_iter()
            .filter(|(path, _)| *path != kept),
    );
    scanned.push((kept.clone(), without_uids.to_json().into_bytes()));
    scanned.push((
        outcome.report_json.clone(),
        without_uids.to_json().into_bytes(),
    ));
    let uid_rows = csv.lines().filter(|line| line.starts_with("UID,")).count();
    assert_eq!(uid_rows, report_uids(&json), "one CSV row per UID");
    let csv_without_uids: String = csv
        .lines()
        .filter(|line| !line.starts_with("UID,"))
        .collect::<Vec<_>>()
        .join("\n");
    scanned.push((outcome.report_csv.clone(), csv_without_uids.into_bytes()));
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

/// How many UIDs the report's JSON lists.
fn report_uids(json: &str) -> usize {
    serde_json::from_str::<DeidReport>(json).unwrap().uids.len()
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

/// The HNC_001-shaped patient of `spec` in `patient/` of a folder of its
/// own, the output going to `out/` beside it. Removed when dropped.
struct HncDir(PathBuf);

impl HncDir {
    fn new(test: &str, spec: &test_corpus::HncSpec) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-deid-hnc-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(
            test_corpus::hnc_session_files(DEFAULT_SEED, spec),
            &dir.join("patient"),
        )
        .unwrap();
        HncDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for HncDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The ROI Names of `file`'s Structure Set ROI Sequence (3006,0020), in
/// order; empty for a file with none.
fn roi_names(file: &DicomFile) -> Vec<String> {
    let Some(Value::Sequence(rois)) = file.body.get(0x3006_0020).map(|e| &e.value) else {
        return Vec::new();
    };
    rois.items
        .iter()
        .map(
            |item| match item.data_set.get(0x3006_0026).map(|e| &e.value) {
                Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
                    .trim_matches(|c| c == '\0' || c == ' ')
                    .to_owned(),
                _ => String::new(),
            },
        )
        .collect()
}

/// @req-7.2 @req-7.3 @integration: bug 1043 on the HNC_001-shaped patient.
/// The whole patient, de-identified with the Basic Profile and Retain
/// Longitudinal Temporal Information with Modified Dates as the dialog
/// opens otherwise, gives copies that open as one patient with the
/// pseudonym's Patient ID, keep every structure name, and a report that
/// lists every UID replaced, old and new.
#[test]
fn the_hnc_patient_de_identifies_as_one_named_patient_with_its_uids_listed() {
    let spec = test_corpus::HncSpec::QUICK;
    let dir = HncDir::new("whole", &spec);
    let mut workspace = Workspace::new();
    workspace.open(&[dir.0.join("patient")], &StdFs);
    assert_eq!(workspace.files().len(), spec.file_count());
    let tree = build_tree(&workspace);
    let mut state = DeidentifyState::new();
    state.open(
        current_patient(&tree, None).unwrap(),
        None,
        &workspace,
        &tree,
        None,
    );
    let modified = sigiledit::deidentify::OFFERED
        .iter()
        .position(|&o| o == sigiledit_standard::DeidOption::RetainLongitudinalModifiedDates)
        .unwrap();
    state.set_option(modified, true);
    state.set_output_folder(dir.0.join("out"));
    state.update(&workspace);
    let Some(Ok(prepared)) = state.prepared() else {
        panic!("a dry run");
    };
    assert!(prepared.warnings.is_empty(), "{:?}", prepared.warnings);
    let input = state.start_run(&workspace, None).expect("the run starts");
    let originals: Vec<DicomFile> = input.files.iter().map(|f| f.file.clone()).collect();
    let outcome = run(input, &StdSaveFs, &AtomicBool::new(false)).expect("written");
    assert_eq!(outcome.written, spec.file_count());
    assert!(outcome.refused.is_empty());

    // The copies open as one patient, ANON-0001, not *(no Patient ID)*.
    let mut copies = Workspace::new();
    copies.open(&[dir.0.join("out")], &StdFs);
    assert_eq!(copies.files().len(), spec.file_count());
    let copies_tree = build_tree(&copies);
    assert_eq!(copies_tree.patients.len(), 1);
    assert_eq!(
        copies_tree.patients[0].key,
        sigiledit_model::PatientKey::Patient {
            id: "ANON-0001".to_owned(),
            issuer: String::new()
        }
    );
    assert_eq!(copies_tree.patients[0].label, "ANON-0001");

    // Every structure keeps its name.
    let structure_set = copies
        .files()
        .iter()
        .find(|open| !roi_names(&open.file).is_empty())
        .expect("the structure set's copy");
    assert_eq!(
        roi_names(&structure_set.file),
        test_corpus::hnc_roi_names(spec.structures)
    );

    // The report lists each Study, Series, SOP Instance and Frame of
    // Reference UID of the originals once, with the new UID its copies
    // have, and no other.
    let report: DeidReport =
        serde_json::from_str(&std::fs::read_to_string(&outcome.report_json).unwrap()).unwrap();
    let mut expected: Vec<String> = Vec::new();
    let mut instances = 0;
    for kind in TargetKind::ALL {
        for original in &originals {
            let old = own(original, kind);
            if !old.is_empty() && !expected.contains(&old) {
                expected.push(old);
                if kind == TargetKind::SopInstance {
                    instances += 1;
                }
            }
        }
    }
    assert_eq!(instances, spec.ct_slices + 1 + spec.plans + spec.doses);
    let listed: HashSet<&str> = report.uids.iter().map(|uid| uid.old.as_str()).collect();
    assert_eq!(listed.len(), report.uids.len(), "each old UID once");
    let expected_set: HashSet<&str> = expected.iter().map(String::as_str).collect();
    assert_eq!(listed, expected_set, "every own UID, and no other");
    // 44 + 1 + 3 + 3 instances, one study, eight series (the CT's, the
    // structure set's, and each plan's and dose's own), and the CT's Frame
    // of Reference: 61, as the run gives it.
    let series = 1 + 1 + spec.plans + spec.doses;
    assert_eq!(report.uids.len(), instances + 1 + series + 1);
    assert_eq!(report.uids.len(), 61);
    let new_uids: HashSet<String> = copies
        .files()
        .iter()
        .flat_map(|open| TargetKind::ALL.map(|kind| own(&open.file, kind)))
        .collect();
    for uid in &report.uids {
        assert!(new_uids.contains(&uid.new), "{} → {}", uid.old, uid.new);
        assert_ne!(uid.old, uid.new);
    }
}
