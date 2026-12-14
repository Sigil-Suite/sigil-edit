// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A de-identification run (requirements 7.3 and 7.5; design page
//! *De-identify*): the de-identified copies of the files in scope, written
//! to the output folder, and the change report beside it. The originals
//! are only read.
//!
//! [`run`] takes what [`input`] gathers from the workspace on the UI
//! thread, so it can run on a thread of its own. In order:
//!
//! 1. **Load in full.** A file loaded header-first ends at Pixel Data, so
//!    the engine could not see what comes after it. Each such file is read
//!    again in full from where it came from (a zip entry from the bytes
//!    kept in memory), and what follows Pixel Data is put after the loaded
//!    elements, pending edits included, as nothing after Pixel Data can be
//!    edited. A file that changed on disk since it was opened, or does not
//!    read, is refused with the reason; so is a deflated one.
//! 2. **De-identify.** The engine and, with *Regenerate UIDs*, the
//!    reference rewrite, as the dry run ([`prepare_files`]). A file with any
//!    failure from the engine is refused: it is not written, and the run
//!    lists it with its reasons.
//! 3. **Plan.** The rest go through F6's *Write copies* plan: *Patient /
//!    Study / Series*, with folders named by [`DeidFolders`], files named
//!    `{Modality}_{SOPInstanceUID}.dcm` from the new UID, or
//!    `{Modality}_{Counter}.dcm` with *Retain UIDs*; a name taken gets a
//!    new one; no change log is exported, no backup kept and no DICOMDIR
//!    written.
//! 4. **Check names.** The patient folder may hold no original Patient's
//!    Name or Patient ID, and no file name's UID may be one the engine
//!    replaced ([`leaked`]); one that does stops the run before anything is
//!    written. The parts the run makes up itself (the study and series
//!    folders, the modality, the counter) are not checked.
//! 5. **Write.** The report, as JSON and CSV, to temporary files beside the
//!    output folder; then the copies, through
//!    [`sigiledit_save::execute()`]'s temporary folder; then the report's
//!    temporary files are renamed into place, and only then is its JSON
//!    kept in the app's data folder as `deid-report-‹stamp›.json`, as
//!    private as the change logs. A failure, or a cancel, at any step
//!    removes what the run made: no output folder, no copy and no report
//!    are left.
//!
//! The run never makes F6's change log ([`sigiledit_save::ChangeLog`]),
//! whose rows hold old and new values: its report is a
//! [`DeidReport`], whose rows have no field for a value. Its one list of
//! values is each UID replaced in the copies written, with its new UID
//! ([`uid_pairs`]), so the user can check that the UIDs changed. The
//! check of names ([`leaked`]) is made on the copies' names only, never on
//! the report, which holds old UIDs on purpose. Its copy in the data
//! folder is named `deid-report-…`, so File › Export Change Log…, which
//! reads `changelog-…`, passes over it.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sigiledit_dicom::{DicomFile, LoadMode, ReadSeek, Value, WriteError};
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::workspace::display_path;
use sigiledit_model::{DeidAction, DeidFailure, FileId, FileStamp, Location, Workspace};
use sigiledit_save::{
    ClashPolicy, DEFAULT_PATTERN, DeidFolders, DeidReport, Layout, SaveFs, SaveMode, SaveOptions,
    UidChoice, failure_reason, path_text, plan_with, temp_name, unique_name, unique_pair,
};
use sigiledit_standard::SpecificCharacterSet;

use crate::deidentify::{Request, copies_workspace, prepare_files, uid_pairs};

/// The pattern a run names its copies with.
pub const UID_PATTERN: &str = DEFAULT_PATTERN;
/// The pattern with *Retain UIDs*, so no original UID is in a name.
pub const COUNTER_PATTERN: &str = "{Modality}_{Counter}.dcm";
/// What the report's copy in the app's data folder is named with.
pub const REPORT_PREFIX: &str = "deid-report-";
/// Why a run stopped when it was cancelled.
pub const CANCELLED: &str = "The run was cancelled. Nothing was written.";

/// (0010,0010) Patient's Name.
const PATIENT_NAME: u32 = 0x0010_0010;
/// (0010,0020) Patient ID.
const PATIENT_ID: u32 = 0x0010_0020;
/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;

/// One file in scope, as the run reads it.
#[derive(Clone, Debug)]
pub struct RunFile {
    /// The open file.
    pub id: FileId,
    /// Where it was read from.
    pub location: Location,
    /// The file as loaded, pending edits included.
    pub file: DicomFile,
    /// A zip entry's bytes; `None` for a disk file.
    pub bytes: Option<std::sync::Arc<[u8]>>,
    /// A disk file's stamp when it was opened.
    pub stamp: Option<FileStamp>,
}

/// What a run needs: see [`input`].
#[derive(Clone, Debug)]
pub struct RunInput {
    /// The files in scope, in order.
    pub files: Vec<RunFile>,
    /// The settings.
    pub request: Request,
    /// Whether loaded files are outside the scope.
    pub outside: bool,
    /// The output folder.
    pub output: PathBuf,
    /// The app's data folder, where the report's copy is kept; `None` keeps
    /// none.
    pub data_dir: Option<PathBuf>,
    /// When the run was made, as the report says it.
    pub run: String,
    /// The same, as the data folder's copy is named.
    pub stamp: String,
}

/// What a run needs of `workspace` for `request`, writing to `output`,
/// keeping the report's copy in `data_dir`, made at `now` (as
/// [`crate::change_log::now`] gives it).
pub fn input(
    workspace: &Workspace,
    request: &Request,
    output: PathBuf,
    data_dir: Option<PathBuf>,
    now: (String, String),
) -> RunInput {
    let files: Vec<RunFile> = request
        .files
        .iter()
        .filter_map(|&id| workspace.get(id))
        .map(|open| RunFile {
            id: open.id,
            location: open.location.clone(),
            file: open.file.clone(),
            bytes: open.bytes.clone(),
            stamp: open.stamp,
        })
        .collect();
    RunInput {
        outside: files.len() < workspace.files().len(),
        files,
        request: request.clone(),
        output,
        data_dir,
        run: now.0,
        stamp: now.1,
    }
}

/// A file the run did not write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// Its own file name, which the dialog shows. Never written to disk.
    pub name: String,
    /// How the report names it: *file 3 (CT)*, with no original text.
    pub label: String,
    /// Why, with no value.
    pub reason: String,
}

/// What a run wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunOutcome {
    /// How many copies were written.
    pub written: usize,
    /// The output folder.
    pub output: PathBuf,
    /// The report's JSON beside the output folder.
    pub report_json: PathBuf,
    /// The report's CSV beside it.
    pub report_csv: PathBuf,
    /// The report's copy in the app's data folder, when one is kept.
    pub kept: Option<PathBuf>,
    /// The files not written, with why.
    pub refused: Vec<Refused>,
    /// What the dry run noted, and anything left behind.
    pub notes: Vec<String>,
}

/// Why a run wrote nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunError {
    /// Why, naming the file or the step.
    pub reason: String,
    /// The files refused before it stopped.
    pub refused: Vec<Refused>,
    /// Whether it stopped because it was cancelled.
    pub cancelled: bool,
}

impl RunError {
    fn new(reason: impl Into<String>, refused: &[Refused]) -> Self {
        RunError {
            reason: reason.into(),
            refused: refused.to_vec(),
            cancelled: false,
        }
    }

    fn cancelled(refused: &[Refused]) -> Self {
        RunError {
            reason: CANCELLED.to_owned(),
            refused: refused.to_vec(),
            cancelled: true,
        }
    }
}

/// The text of the top-level element `tag` of `file`, without padding.
fn text(file: &DicomFile, tag: u32) -> String {
    sigiledit_model::text::string(&file.body, tag, &SpecificCharacterSet::default())
        .unwrap_or_default()
}

/// How the report names file `index` (from 0) of the scope: *file 3 (CT)*.
fn label(index: usize, file: &DicomFile) -> String {
    let modality = text(file, MODALITY);
    let modality = if modality.is_empty() {
        "Unknown".to_owned()
    } else {
        modality
    };
    format!("file {} ({modality})", index + 1)
}

/// Whether `file` stops at Pixel Data, so what follows it is not loaded.
fn partly_loaded(file: &DicomFile) -> bool {
    file.body
        .elements
        .iter()
        .any(|element| element.value == Value::NotLoaded)
}

/// `run` as the engine must see it: whole. A file loaded header-first is
/// read again in full, and what comes after Pixel Data put after the
/// loaded elements, which keep their pending edits; see the [module
/// documentation](self). Why not, when it cannot be.
fn load_full(run: &RunFile, fs: &dyn SaveFs) -> Result<DicomFile, String> {
    if run.file.deflated_body.is_some() {
        return Err(
            failure_reason(DeidFailure::Edit(sigiledit_dicom::EditError::Deflated)).to_owned(),
        );
    }
    let Some(at) = run
        .file
        .body
        .elements
        .iter()
        .position(|element| element.value == Value::NotLoaded)
    else {
        return Ok(run.file.clone());
    };
    let full = match (&run.location, &run.bytes) {
        (_, Some(bytes)) => sigiledit_dicom::parse_bytes(bytes, LoadMode::Full)
            .map_err(|error| format!("it could not be read in full: {error}"))?,
        (Location::Disk(path), None) => {
            if fs.stamp(path).ok() != run.stamp {
                return Err(
                    "it changed on disk since it was opened; reload it and run again".to_owned(),
                );
            }
            let source: Box<dyn ReadSeek> = fs
                .open_source(path)
                .map_err(|error| format!("it could not be read in full: {error}"))?;
            // The handle is dropped when parsed, before anything is written.
            sigiledit_dicom::parse(source, LoadMode::Full)
                .map_err(|error| format!("it could not be read in full: {error}"))?
        }
        (Location::ZipEntry { .. }, None) => {
            return Err("its bytes from the zip are not in memory".to_owned());
        }
    };
    let tag = run.file.body.elements[at].tag;
    let Some(from) = full
        .body
        .elements
        .iter()
        .position(|element| element.tag == tag)
    else {
        return Err("its Pixel Data was not found when it was read in full".to_owned());
    };
    if partly_loaded(&full) {
        return Err("it could not be read in full".to_owned());
    }
    let mut whole = run.file.clone();
    whole.body.elements.truncate(at);
    whole
        .body
        .elements
        .extend(full.body.elements.into_iter().skip(from));
    whole.pixel_data = full.pixel_data;
    whole.source_len = full.source_len;
    whole.mode = LoadMode::Full;
    Ok(whole)
}

/// Whether `name` holds `value` as a whole word, ignoring case: with no
/// letter or digit just before or after it.
pub(crate) fn holds(name: &str, value: &str) -> bool {
    let (name, value) = (name.to_lowercase(), value.to_lowercase());
    if value.is_empty() {
        return false;
    }
    name.match_indices(&value).any(|(at, _)| {
        let before = name[..at].chars().next_back();
        let after = name[at + value.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// `component` without a clash's ` (2)`: `name (2).dcm` → `name.dcm`.
fn without_clash(component: &str) -> String {
    match (component.rfind(" ("), component.rfind(')')) {
        (Some(open), Some(close))
            if close > open
                && component[open + 2..close]
                    .chars()
                    .all(|c| c.is_ascii_digit()) =>
        {
            format!("{}{}", &component[..open], &component[close + 1..])
        }
        _ => component.to_owned(),
    }
}

/// What original value in `forbidden` the copy at `relative` (under the
/// output folder: *Patient / Study / Series / file*) would hold in its
/// name, if any. Only the parts that come from the file's values are
/// checked, each against what can be there:
///
/// - the patient folder, named for the new Patient ID, holds no original
///   Patient's Name or Patient ID as a whole word, and is no replaced UID;
/// - the file name's UID, the part of `{Modality}_{UID}.dcm` after its last
///   `_`, is no replaced UID, compared whole.
///
/// The study and series folders, the modality, the `2.25` root of a new
/// UID, the counter and a clash's ` (2)` are the run's own, so an original
/// Patient ID such as `2` or `CT` is not found in them.
fn leaked(relative: &Path, forbidden: &[(String, &'static str)]) -> Option<&'static str> {
    let parts: Vec<String> = relative
        .iter()
        .map(|part| without_clash(&part.to_string_lossy()))
        .collect();
    let is_uid = |text: &str, value: &str, what: &str| what == "UID" && text == value;
    let mut found = None;
    if let Some(patient) = parts.first().filter(|_| parts.len() > 1) {
        found = forbidden.iter().find(|(value, what)| {
            is_uid(patient, value, what) || (*what != "UID" && holds(patient, value))
        });
    }
    if found.is_none()
        && let Some(file) = parts.last()
    {
        let stem = match file.len().checked_sub(4) {
            Some(at) if file.is_char_boundary(at) && file[at..].eq_ignore_ascii_case(".dcm") => {
                &file[..at]
            }
            _ => file.as_str(),
        };
        let uid = stem.rsplit_once('_').map_or(stem, |(_, uid)| uid);
        found = forbidden
            .iter()
            .find(|(value, what)| is_uid(uid, value, what));
    }
    found.map(|(_, what)| *what)
}

/// Adds `value`, without its padding, to `values` as `what`, unless it is
/// empty or `seen` holds it already, ignoring case.
fn add_value(
    values: &mut Vec<(String, &'static str)>,
    seen: &mut HashSet<String>,
    value: &str,
    what: &'static str,
) {
    let value = value.trim_matches(|c| c == '\0' || c == ' ');
    if !value.is_empty() && seen.insert(value.to_lowercase()) {
        values.push((value.to_owned(), what));
    }
}

/// The original values of `files` no patient folder of the output may hold
/// as a whole word, each with what it is: every Patient's Name (whole, and
/// each part of three or more characters) and Patient ID, once each,
/// ignoring case. The dialog's pseudonyms avoid them too
/// ([`crate::deidentify::pseudonyms`]), so its defaults never stop a run.
pub(crate) fn patient_values<'a>(
    files: impl IntoIterator<Item = &'a DicomFile>,
) -> Vec<(String, &'static str)> {
    let mut values = Vec::new();
    let mut seen = HashSet::new();
    for file in files {
        let name = text(file, PATIENT_NAME);
        add_value(&mut values, &mut seen, &name, "Patient's Name");
        for part in name.split(['^', '=']) {
            if part.trim().chars().count() >= 3 {
                add_value(&mut values, &mut seen, part, "Patient's Name");
            }
        }
        add_value(
            &mut values,
            &mut seen,
            &text(file, PATIENT_ID),
            "Patient ID",
        );
    }
    values
}

/// The original values no name in the output may hold, each with what it
/// is: the [`patient_values`] of `originals`, and every UID the engine
/// replaced.
fn forbidden(
    originals: &[DicomFile],
    changes: &[sigiledit_model::DeidChange],
) -> Vec<(String, &'static str)> {
    let mut values = patient_values(originals);
    let mut seen: HashSet<String> = values
        .iter()
        .map(|(value, _)| value.to_lowercase())
        .collect();
    for change in changes {
        if !matches!(change.action, DeidAction::NewUid | DeidAction::Replaced) {
            continue;
        }
        let Some(element) = originals
            .get(change.file)
            .and_then(|file| sigiledit_model::tags::path::element_at(file, &change.path))
        else {
            continue;
        };
        if element.vr.0 != *b"UI" {
            continue;
        }
        if let Value::Bytes(bytes) = &element.value {
            for uid in String::from_utf8_lossy(bytes).split('\\') {
                add_value(&mut values, &mut seen, uid, "UID");
            }
        }
    }
    values
}

/// The disk, as the run writes through it: once `cancel` is set, every
/// step that makes or moves a file fails, so [`sigiledit_save::execute()`]
/// stops and removes what it made. Removing never fails for it.
struct Cancellable<'a> {
    inner: &'a dyn SaveFs,
    cancel: &'a AtomicBool,
}

impl Cancellable<'_> {
    fn check(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::SeqCst) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the run was cancelled",
            ))
        } else {
            Ok(())
        }
    }
}

impl SaveFs for Cancellable<'_> {
    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        self.inner.stamp(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        self.inner.list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }
    fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        self.inner.open_source(path)
    }
    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        self.check().map_err(WriteError::Io)?;
        self.inner.write_temp(temp, write)
    }
    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        self.check()?;
        self.inner.create_dir_all(dir)
    }
    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.check()?;
        self.inner.copy_backup(from, to)
    }
    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
        self.check()?;
        self.inner.swap(temp, target)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }
    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        self.inner.remove_dir(dir)
    }
    fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        self.inner.read_back(path)
    }
    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.check()?;
        self.inner.write_journal(path, bytes)
    }
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.check()?;
        self.inner.write_private(path, bytes)
    }
    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.check()?;
        self.inner.write_new(path, bytes)
    }
    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.inner.read_journal(path)
    }
    fn remove_journal(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_journal(path)
    }
}

/// The files the run made outside the copies, removed when it fails.
#[derive(Default)]
struct Made {
    files: Vec<PathBuf>,
}

impl Made {
    fn remove(&self, fs: &dyn SaveFs) {
        for file in &self.files {
            let _ = fs.remove_file(file);
        }
    }
}

/// `path` under `root`, its parts joined by `/`, as the report names it.
fn relative_text(path: &Path, root: &Path) -> String {
    let rest = path.strip_prefix(root).unwrap_or(path);
    rest.iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The folders from `folder` up that are not on disk, deepest first, up to
/// `stop`'s parent.
fn missing(fs: &dyn SaveFs, folder: &Path, stop: &Path) -> Vec<PathBuf> {
    let top = stop.parent().unwrap_or(stop);
    folder
        .ancestors()
        .take_while(|dir| *dir != top && dir.starts_with(stop))
        .filter(|dir| !fs.exists(dir))
        .map(Path::to_path_buf)
        .collect()
}

/// Runs a de-identification: see the [module documentation](self). `fs`
/// is the disk; `cancel`, once set, stops the run, until its copies are in
/// place, leaving nothing behind.
pub fn run(input: RunInput, fs: &dyn SaveFs, cancel: &AtomicBool) -> Result<RunOutcome, RunError> {
    let cancelled = || cancel.load(Ordering::SeqCst);
    let mut refused: Vec<Refused> = Vec::new();

    // 1. Load in full.
    let mut loaded: Vec<(usize, FileId, DicomFile)> = Vec::new();
    for (index, file) in input.files.iter().enumerate() {
        if cancelled() {
            return Err(RunError::cancelled(&refused));
        }
        match load_full(file, fs) {
            Ok(whole) => loaded.push((index, file.id, whole)),
            Err(reason) => refused.push(Refused {
                name: file.location.file_name(),
                label: label(index, &file.file),
                reason,
            }),
        }
    }

    // 2. De-identify, and refuse every file with a failure.
    let ids: Vec<FileId> = loaded.iter().map(|(_, id, _)| *id).collect();
    let originals: Vec<DicomFile> = loaded.iter().map(|(_, _, file)| file.clone()).collect();
    let prepared = prepare_files(ids, &originals, &input.request, input.outside)
        .map_err(|error| RunError::new(format!("{error}. Nothing was written."), &refused))?;
    let mut kept: Vec<usize> = Vec::new();
    // In the scope's order, those refused at loading among them.
    let mut order: Vec<usize> = (0..input.files.len())
        .filter(|index| !loaded.iter().any(|(at, _, _)| at == index))
        .collect();
    for (at, (index, _, original)) in loaded.iter().enumerate() {
        let mut reasons: Vec<String> = Vec::new();
        for change in prepared.changes.iter().filter(|change| change.file == at) {
            if let DeidAction::Failed(failure) = change.action {
                let reason = format!("{}: {}", path_text(&change.path), failure_reason(failure));
                if !reasons.contains(&reason) {
                    reasons.push(reason);
                }
            }
        }
        if reasons.is_empty() {
            kept.push(at);
        } else {
            order.push(*index);
            refused.push(Refused {
                name: input.files[*index].location.file_name(),
                label: label(*index, original),
                reason: reasons.join("; "),
            });
        }
    }
    let mut ordered: Vec<(usize, Refused)> = order.into_iter().zip(refused).collect();
    ordered.sort_by_key(|(index, _)| *index);
    let refused: Vec<Refused> = ordered.into_iter().map(|(_, refused)| refused).collect();
    if kept.is_empty() {
        return Err(RunError::new(
            "No file could be de-identified, so nothing was written.",
            &refused,
        ));
    }
    if cancelled() {
        return Err(RunError::cancelled(&refused));
    }

    // 3. Plan the copies kept.
    let copies: Vec<DicomFile> = kept
        .iter()
        .map(|&at| prepared.files[at].1.clone())
        .collect();
    let folders = DeidFolders::new(&copies);
    let scratch = copies_workspace(copies);
    let mut options = SaveOptions::new("");
    options.mode = SaveMode::Copies;
    options.layout = Layout::PatientStudySeries;
    options.include_unedited = true;
    options.export_change_log = false;
    options.keep_backups = false;
    options.clash = ClashPolicy::RenameNew;
    options.rebuild_dicomdir = false;
    options.uids = UidChoice::Keep;
    options.output_folder = Some(input.output.clone());
    options.pattern = if input.request.options.retain_uids {
        COUNTER_PATTERN.to_owned()
    } else {
        UID_PATTERN.to_owned()
    };
    let plan = plan_with(&scratch, &options, fs, &folders);
    if let Some(reason) = plan.copies_blocked() {
        return Err(RunError::new(
            format!("{reason} Nothing was written."),
            &refused,
        ));
    }
    // Each plan entry's index among the copies kept.
    let at_of = |id: FileId| scratch.files().iter().position(|open| open.id == id);

    // 4. No name may hold an original value.
    let forbidden = forbidden(&originals, &prepared.changes);
    for entry in &plan.entries {
        let relative = entry
            .target
            .strip_prefix(&input.output)
            .unwrap_or(&entry.target);
        if let Some(what) = leaked(relative, &forbidden) {
            let file = at_of(entry.file)
                .map(|at| label(loaded[kept[at]].0, &loaded[kept[at]].2))
                .unwrap_or_default();
            return Err(RunError::new(
                format!(
                    "A folder or file name of {file} would hold an original {what}, so nothing was written. Type a new value for it."
                ),
                &refused,
            ));
        }
    }

    // The report.
    let mut report = DeidReport::new(&input.run);
    for entry in &plan.entries {
        let Some(at) = at_of(entry.file) else {
            continue;
        };
        let original = kept[at];
        let mut changes: Vec<(&sigiledit_model::ElementPath, DeidAction)> = prepared
            .changes
            .iter()
            .filter(|change| change.file == original)
            .map(|change| (&change.path, change.action))
            .collect();
        for (copy, path) in &prepared.references {
            let listed = changes
                .iter()
                .any(|(known, action)| *known == path && *action != DeidAction::Kept);
            if *copy == original && !listed {
                changes.push((path, DeidAction::NewUid));
            }
        }
        report.add_file(relative_text(&entry.target, &input.output), changes);
    }
    for refused in &refused {
        report.add_refused(refused.label.clone(), refused.reason.clone());
    }
    let written: HashSet<usize> = kept.iter().copied().collect();
    let copies: Vec<&DicomFile> = prepared.files.iter().map(|(_, file)| file).collect();
    for (old, new) in uid_pairs(&originals, &copies, &prepared.changes, |at| {
        written.contains(&at)
    }) {
        report.add_uid(old, new);
    }
    if cancelled() {
        return Err(RunError::cancelled(&refused));
    }

    // 5. Write: the report's temporary files, the copies, the report
    // renamed into place, then its private copy.
    let disk = Cancellable { inner: fs, cancel };
    let parent = input
        .output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| RunError::new(sigiledit_save::OUTPUT_FOLDER_IS_ROOT, &refused))?;
    let output_name = input
        .output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut listing = fs.list(parent).unwrap_or_default();
    if let Some(temp) = plan.temp_folder.as_ref().and_then(|temp| temp.file_name()) {
        listing.push(temp.to_string_lossy().into_owned());
    }
    let (json_name, csv_name) = unique_pair(
        listing.iter().map(String::as_str),
        &format!("{output_name}-report"),
        ".json",
        ".csv",
    );
    let (json, csv) = (parent.join(&json_name), parent.join(&csv_name));
    listing.extend([json_name.clone(), csv_name.clone()]);
    let json_temp = parent.join(temp_name(&json_name, listing.iter().map(String::as_str)));
    listing.push(
        json_temp
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    );
    let csv_temp = parent.join(temp_name(&csv_name, listing.iter().map(String::as_str)));

    let mut made = Made::default();
    let fail = |made: &Made, reason: String| {
        made.remove(fs);
        if cancelled() {
            RunError::cancelled(&refused)
        } else {
            RunError::new(reason, &refused)
        }
    };
    let report_json = report.to_json();
    for (temp, bytes) in [
        (&json_temp, report_json.as_bytes()),
        (&csv_temp, report.to_csv().as_bytes()),
    ] {
        if let Err(error) = disk.write_new(temp, bytes) {
            return Err(fail(
                &made,
                format!(
                    "Couldn't write the change report {}: {error}. Nothing was written.",
                    display_path(temp)
                ),
            ));
        }
        made.files.push(temp.clone());
    }
    // The folders the copies make, so they can be removed again if the
    // report cannot be put in place.
    let mut new_folders: Vec<PathBuf> = Vec::new();
    for entry in &plan.entries {
        for folder in missing(fs, &entry.folder, &input.output) {
            if !new_folders.contains(&folder) {
                new_folders.push(folder);
            }
        }
    }
    new_folders.sort_by_key(|folder| std::cmp::Reverse(folder.components().count()));

    let written = match sigiledit_save::execute(&plan, &scratch, &disk, None) {
        Ok(written) => written,
        Err(error) => {
            let file = error
                .file
                .as_deref()
                .and_then(|name| plan.entries.iter().find(|e| e.source.file_name() == name))
                .and_then(|entry| at_of(entry.file))
                .map(|at| label(loaded[kept[at]].0, &loaded[kept[at]].2));
            let mut reason = match file {
                Some(file) => format!("Couldn't write {file}: {}", error.reason),
                None => format!("Couldn't write the copies: {}", error.reason),
            };
            reason.push_str(&format!(", while {}.", error.step.doing()));
            if error.swapped.is_empty() {
                reason.push_str(" Nothing was written.");
            } else {
                reason.push_str(&format!(
                    " {} could not be removed from the output folder.",
                    count_text(error.swapped.len(), "copy", "copies")
                ));
            }
            return Err(fail(&made, reason));
        }
    };

    // The copies are in place: the report follows them, then its copy in
    // the data folder. Should either fail, the copies and the report go
    // again, so no output is left without its report, and no report is
    // kept for output that is not there.
    let undo = |made: &Made, placed: &[&PathBuf], reason: String| {
        for copy in &written.copies {
            let _ = fs.remove_file(copy);
        }
        for folder in &new_folders {
            let _ = fs.remove_dir(folder);
        }
        for target in placed {
            let _ = fs.remove_file(target);
        }
        fail(made, reason)
    };
    let mut placed: Vec<&PathBuf> = Vec::new();
    for (temp, target) in [(&json_temp, &json), (&csv_temp, &csv)] {
        if let Err(error) = fs.swap(temp, target) {
            return Err(undo(
                &made,
                &placed,
                format!(
                    "Couldn't put the change report in place at {}: {error}. Nothing was written.",
                    display_path(target)
                ),
            ));
        }
        placed.push(target);
    }

    let kept_copy = match &input.data_dir {
        Some(dir) => {
            let names = fs.list(dir).unwrap_or_default();
            let name = unique_name(
                names.iter().map(String::as_str),
                &format!("{REPORT_PREFIX}{}.json", input.stamp),
            );
            let path = dir.join(name);
            if let Err(error) = disk.write_private(&path, report_json.as_bytes()) {
                let _ = fs.remove_file(&path);
                return Err(undo(
                    &made,
                    &placed,
                    format!(
                        "Couldn't keep the change report in SigilEdit's data folder: {error}. Nothing was written."
                    ),
                ));
            }
            Some(path)
        }
        None => None,
    };

    let mut notes = prepared.warnings.clone();
    notes.extend(written.left_behind.clone());
    Ok(RunOutcome {
        written: written.copies.len(),
        output: input.output,
        report_json: json,
        report_csv: csv,
        kept: kept_copy,
        refused,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::HashMap;

    use sigiledit_dicom::{ElementPath, Length, Vr, parse_bytes};
    use sigiledit_model::{DeidOptions, PatientTree, StdFs, build_tree};
    use sigiledit_save::StdSaveFs;

    use crate::deidentify::{DeidentifyState, current_patient};
    use crate::test_support::SessionDir;

    /// When the tests' runs are made.
    fn now() -> (String, String) {
        (
            "2026-12-10T10:00:00+00:00".to_owned(),
            "20261210-100000".to_owned(),
        )
    }

    /// The workspace opened from `paths`, and its tree.
    fn opened(paths: &[PathBuf]) -> (Workspace, PatientTree) {
        let mut workspace = Workspace::new();
        workspace.open(paths, &StdFs);
        let tree = build_tree(&workspace);
        (workspace, tree)
    }

    /// What the dialog's primary button gives for the first patient of the
    /// files in `dir/patient`, written to `dir/out`, the report kept in
    /// `dir/data`.
    fn dialog_input(dir: &SessionDir, change: impl FnOnce(&mut DeidentifyState)) -> RunInput {
        let (workspace, tree) = opened(&[dir.path("patient")]);
        let mut state = DeidentifyState::new();
        let patient = current_patient(&tree, None).expect("a patient");
        state.open(patient, None, &workspace, &tree, None);
        state.set_output_folder(dir.path("out"));
        change(&mut state);
        state.update(&workspace);
        let mut input = state
            .start_run(&workspace, Some(&dir.path("data")))
            .expect("the run starts");
        (input.run, input.stamp) = now();
        input
    }

    /// Every file under `dir`, with its bytes, sorted.
    fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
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

    /// The names in `dir` but its data folder, which must hold nothing:
    /// what a run that failed may leave there is the folder alone, which
    /// the app keeps anyway.
    fn left(dir: &SessionDir) -> Vec<String> {
        assert!(
            names(&dir.path("data")).is_empty(),
            "{:?}",
            names(&dir.path("data"))
        );
        names(&dir.path(""))
            .into_iter()
            .filter(|name| name != "data")
            .collect()
    }

    /// The names in the folder `dir`.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// A corpus file, parsed whole.
    fn corpus(name: &str) -> (Vec<u8>, DicomFile) {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus.files.iter().find(|f| f.name == name).unwrap();
        let parsed = parse_bytes(&file.bytes, LoadMode::Full).unwrap();
        (file.bytes.clone(), parsed)
    }

    /// `file` as the run's file `index`, from a disk file named `name`.
    fn run_file(index: u64, name: &str, file: DicomFile) -> RunFile {
        RunFile {
            id: FileId(index),
            location: Location::Disk(PathBuf::from(name)),
            file,
            bytes: None,
            stamp: None,
        }
    }

    /// A run of `files` with `options` to `dir/out`.
    fn input_of(dir: &SessionDir, files: Vec<RunFile>, options: DeidOptions) -> RunInput {
        RunInput {
            request: Request {
                files: files.iter().map(|f| f.id).collect(),
                options,
                offset: -42,
                typed: HashMap::new(),
                per_patient: Vec::new(),
            },
            files,
            outside: false,
            output: dir.path("out"),
            data_dir: Some(dir.path("data")),
            run: now().0,
            stamp: now().1,
        }
    }

    /// Sets the text of the top-level `tag` of `file`.
    fn set(file: &mut DicomFile, tag: u32, value: &str) {
        file.set_value(&ElementPath::top(tag), value.as_bytes().to_vec())
            .unwrap();
    }

    // @req-7.3 @req-7.5 @unit: a run writes each copy at Patient/Study/
    // Series with de-identified names, and its report beside the output
    // folder and in the data folder; the originals are unchanged, and no
    // backup, change log or DICOMDIR is written.
    #[test]
    fn a_run_writes_the_copies_and_the_report_beside_them() {
        let dir = SessionDir::new("deid-run-writes");
        let originals = tree(&dir.path("patient"));
        let input = dialog_input(&dir, |_| {});
        let files = input.files.len();
        let outcome = run(input, &StdSaveFs, &AtomicBool::new(false)).expect("written");
        assert_eq!(outcome.written, files);
        assert!(outcome.refused.is_empty());
        assert_eq!(tree(&dir.path("patient")), originals, "originals unchanged");

        let copies = tree(&dir.path("out"));
        assert_eq!(copies.len(), files);
        for (path, bytes) in &copies {
            let parts: Vec<String> = path
                .strip_prefix(dir.path("out"))
                .unwrap()
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            assert_eq!(parts.len(), 4, "{parts:?}");
            assert_eq!(parts[0], "ANON-0001", "the pseudonym's folder");
            assert!(parts[1].starts_with("Study "), "{parts:?}");
            assert!(parts[2].starts_with("Series "), "{parts:?}");
            assert!(
                parts[3].ends_with(".dcm") && parts[3].contains("_2.25."),
                "{parts:?}"
            );
            let copy = parse_bytes(bytes, LoadMode::Full).unwrap();
            assert!(!partly_loaded(&copy));
            assert_eq!(text(&copy, PATIENT_NAME), "ANON-0001");
            assert_eq!(text(&copy, PATIENT_ID), "ANON-0001");
        }
        let all = copies
            .iter()
            .map(|(p, _)| p.to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
            .join("\n");
        for left in [
            "changelog",
            ".sigiledit-backups",
            "dicomdir",
            "sigiledit-tmp",
        ] {
            assert!(!all.contains(left), "{left} in the output");
        }

        // The report, beside the output folder, never in it.
        assert_eq!(
            names(&dir.path("")),
            [
                "data",
                "out",
                "out-report.csv",
                "out-report.json",
                "patient"
            ]
        );
        assert_eq!(outcome.report_json, dir.path("out-report.json"));
        let report: DeidReport =
            serde_json::from_str(&std::fs::read_to_string(&outcome.report_json).unwrap()).unwrap();
        assert_eq!(report.files.len(), files);
        assert_eq!(report.statement, sigiledit_model::NO_GUARANTEE);
        for file in &report.files {
            assert!(file.file.starts_with("ANON-0001/Study "), "{}", file.file);
            assert!(!file.changes.is_empty());
            assert!(file.changes.iter().any(|row| row.action == "emptied"));
            assert!(file.changes.iter().any(|row| row.action == "new UID"));
        }
        let csv = std::fs::read_to_string(&outcome.report_csv).unwrap();
        assert_eq!(
            csv.lines().last(),
            Some(format!("{},,", sigiledit_model::NO_GUARANTEE).as_str())
        );
        let kept = outcome.kept.expect("a copy in the data folder");
        assert_eq!(
            names(&dir.path("data")),
            ["deid-report-20261210-100000.json"]
        );
        assert_eq!(
            std::fs::read(&kept).unwrap(),
            std::fs::read(&outcome.report_json).unwrap()
        );

        // Each original UID is listed once with the new one its copy has.
        let (workspace, _) = opened(&[dir.path("patient")]);
        let written_copies: Vec<DicomFile> = copies
            .iter()
            .map(|(_, bytes)| parse_bytes(bytes, LoadMode::Full).unwrap())
            .collect();
        for open in workspace.files() {
            let old = text(&open.file, 0x0008_0018);
            let listed: Vec<_> = report.uids.iter().filter(|uid| uid.old == old).collect();
            assert_eq!(listed.len(), 1, "{old}");
            assert!(listed[0].new.starts_with("2.25."));
            assert_eq!(
                written_copies
                    .iter()
                    .filter(|copy| text(copy, 0x0008_0018) == listed[0].new)
                    .count(),
                1,
                "the new UID is its copy's"
            );
        }
        assert!(csv.contains(&format!("UID,{},replaced by ", report.uids[0].old)));

        // No original identifier in any name, nor in the report but its
        // list of UIDs.
        let without_uids = DeidReport {
            uids: Vec::new(),
            ..report
        };
        let mut written = all.clone();
        written.push_str(&without_uids.to_json());
        written.push_str(&without_uids.to_csv());
        for open in workspace.files() {
            for tag in [
                PATIENT_NAME,
                PATIENT_ID,
                0x0020_000D,
                0x0020_000E,
                0x0008_0018,
            ] {
                let value = text(&open.file, tag);
                if !value.is_empty() {
                    assert!(
                        !written.contains(&value.to_lowercase()) && !written.contains(&value),
                        "{value}"
                    );
                }
            }
        }
    }

    const DEID_PATIENT_FOLDER_NAME: &str = sigiledit_save::DEID_PATIENT_FOLDER;

    // @req-7.2 @unit: Patient Name and Patient ID cleared in the dialog are
    // empty in the copies, which go in the folder for an empty Patient ID:
    // empty only when the user chooses it.
    #[test]
    fn a_cleared_pseudonym_leaves_name_and_id_empty() {
        let dir = SessionDir::new("deid-run-cleared");
        let input = dialog_input(&dir, |state| {
            state.set_value(0, "");
            state.set_value(1, "");
        });
        assert!(input.request.typed.is_empty(), "{:?}", input.request.typed);
        run(input, &StdSaveFs, &AtomicBool::new(false)).expect("written");
        for (path, bytes) in tree(&dir.path("out")) {
            let relative = path.strip_prefix(dir.path("out")).unwrap();
            assert_eq!(
                relative.iter().next().unwrap().to_string_lossy(),
                DEID_PATIENT_FOLDER_NAME
            );
            let copy = parse_bytes(&bytes, LoadMode::Full).unwrap();
            assert_eq!(text(&copy, PATIENT_NAME), "");
            assert_eq!(text(&copy, PATIENT_ID), "");
        }
    }

    // @req-7.5 @unit: a file with any failure from the engine is not
    // written, and is listed with its reason: a deflated body, a repeated
    // tag, a sequence of undefined length, a date that cannot be shifted.
    #[test]
    fn a_file_with_any_failure_is_not_written_and_says_why() {
        let dir = SessionDir::empty("deid-run-failures");
        let (_, good) = corpus("good/ct-1.dcm");
        let mut repeated = good.clone();
        let name = repeated.body.get(PATIENT_NAME).unwrap().clone();
        repeated.body.elements.push(name);
        let mut raw = good.clone();
        let mut sequence = raw.body.get(PATIENT_NAME).unwrap().clone();
        sequence.tag = 0x0040_A730;
        sequence.vr = Vr::SQ;
        sequence.length = Length::Undefined;
        sequence.value = Value::Bytes(vec![0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0]);
        let at = raw
            .body
            .elements
            .iter()
            .position(|e| e.tag > 0x0040_A730)
            .unwrap();
        raw.body.elements.insert(at, sequence);
        let mut date = good.clone();
        set(&mut date, 0x0008_0020, "20261341");
        let (_, deflated) = corpus("variants/reg-deflated.dcm");
        let files = vec![
            run_file(0, "good.dcm", good),
            run_file(1, "repeated.dcm", repeated),
            run_file(2, "raw.dcm", raw),
            run_file(3, "date.dcm", date),
            run_file(4, "deflated.dcm", deflated),
        ];
        let options = DeidOptions {
            retain_longitudinal_modified_dates: true,
            ..DeidOptions::default()
        };
        let outcome = run(
            input_of(&dir, files, options),
            &StdSaveFs,
            &AtomicBool::new(false),
        )
        .expect("the good file is written");
        assert_eq!(outcome.written, 1);
        let refused: Vec<(&str, &str)> = outcome
            .refused
            .iter()
            .map(|r| (r.name.as_str(), r.reason.as_str()))
            .collect();
        assert_eq!(refused.len(), 4, "{refused:?}");
        assert_eq!(refused[0].0, "repeated.dcm");
        assert!(
            refused[0]
                .1
                .contains("(0010,0010) Patient's Name: the tag appears twice"),
            "{refused:?}"
        );
        assert_eq!(refused[1].0, "raw.dcm");
        assert!(refused[1].1.contains("undefined length"), "{refused:?}");
        assert_eq!(refused[2].0, "date.dcm");
        assert!(
            refused[2]
                .1
                .contains("(0008,0020) Study Date: a date that cannot be shifted"),
            "{refused:?}"
        );
        assert_eq!(refused[3].0, "deflated.dcm");
        assert!(refused[3].1.contains("deflated"), "{refused:?}");
        assert_eq!(tree(&dir.path("out")).len(), 1);

        // The report names them by label, never by their own name.
        let report = std::fs::read_to_string(&outcome.report_json).unwrap();
        assert!(report.contains("file 2 (CT)") && report.contains("file 5 ("));
        assert!(!report.contains("repeated.dcm"));

        // With every file refused, nothing at all is written.
        let dir = SessionDir::empty("deid-run-all-refused");
        let (_, deflated) = corpus("variants/reg-deflated.dcm");
        let error = run(
            input_of(
                &dir,
                vec![run_file(0, "deflated.dcm", deflated)],
                DeidOptions::default(),
            ),
            &StdSaveFs,
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(error.refused.len(), 1);
        assert!(
            names(&dir.path("")).is_empty(),
            "{:?}",
            names(&dir.path(""))
        );
    }

    /// The CT with a private element after Pixel Data, which a header-first
    /// load does not see: (7FE1,0010), a Private Creator *ACME*.
    fn ct_with_trailing_private() -> Vec<u8> {
        let (mut bytes, _) = corpus("good/ct-1.dcm");
        bytes.extend_from_slice(&[
            0xE1, 0x7F, 0x10, 0x00, b'L', b'O', 4, 0, b'A', b'C', b'M', b'E',
        ]);
        let whole = parse_bytes(&bytes, LoadMode::Full).unwrap();
        assert!(
            whole.body.get(0x7FE1_0010).is_some(),
            "explicit VR little endian"
        );
        bytes
    }

    // @req-7.5 @unit: a file loaded header-first is read in full, so what
    // follows Pixel Data goes through the engine too, its pending edits
    // kept; one changed on disk since it was opened is refused.
    #[test]
    fn a_header_first_file_is_read_in_full_or_refused() {
        let dir = SessionDir::empty("deid-run-full");
        std::fs::create_dir_all(dir.path("patient")).unwrap();
        std::fs::write(dir.path("patient/ct.dcm"), ct_with_trailing_private()).unwrap();
        let input = dialog_input(&dir, |_| {});
        assert_eq!(input.files.len(), 1);
        assert_eq!(input.files[0].file.mode, LoadMode::HeaderFirst);
        assert!(
            input.files[0].file.body.get(0x7FE1_0010).is_none(),
            "not seen at load"
        );
        let whole = load_full(&input.files[0], &StdSaveFs).unwrap();
        assert!(whole.body.get(0x7FE1_0010).is_some());
        assert!(!partly_loaded(&whole));

        let outcome = run(input.clone(), &StdSaveFs, &AtomicBool::new(false)).unwrap();
        let (_, bytes) = &tree(&dir.path("out"))[0];
        let copy = parse_bytes(bytes, LoadMode::Full).unwrap();
        assert!(
            copy.body.get(0x7FE1_0010).is_none(),
            "the private element is removed"
        );
        let (_, original) = corpus("good/ct-1.dcm");
        assert_eq!(
            copy.body.get(0x7FE0_0010).map(|e| &e.value),
            original.body.get(0x7FE0_0010).map(|e| &e.value),
            "Pixel Data as it was"
        );
        let report = std::fs::read_to_string(&outcome.report_json).unwrap();
        assert!(report.contains("(7FE1,0010)"), "listed as removed");

        // A pending edit before Pixel Data is kept.
        let mut edited = input.files[0].clone();
        set(&mut edited.file, 0x0008_0080, "EDITED");
        let whole = load_full(&edited, &StdSaveFs).unwrap();
        assert_eq!(text(&whole, 0x0008_0080), "EDITED");
        assert!(whole.body.get(0x7FE1_0010).is_some());

        // Changed on disk since it was opened: refused, nothing written.
        let dir = SessionDir::empty("deid-run-changed");
        std::fs::create_dir_all(dir.path("patient")).unwrap();
        std::fs::write(dir.path("patient/ct.dcm"), ct_with_trailing_private()).unwrap();
        let input = dialog_input(&dir, |_| {});
        let mut longer = ct_with_trailing_private();
        longer.extend_from_slice(&[0xE1, 0x7F, 0x11, 0x00, b'L', b'O', 2, 0, b'X', b' ']);
        std::fs::write(dir.path("patient/ct.dcm"), longer).unwrap();
        let error = run(input, &StdSaveFs, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(error.refused.len(), 1);
        assert!(
            error.refused[0].reason.contains("changed on disk"),
            "{error:?}"
        );
        assert!(!dir.path("out").exists());
    }

    #[test]
    fn a_value_is_held_only_as_a_whole_word() {
        assert!(holds("SYN-0001", "syn-0001"));
        assert!(holds("CT_SYN-0001 (2).dcm", "SYN-0001"));
        assert!(!holds("CT_000011.dcm", "1"));
        assert!(!holds("Series 1 CT", "SYN"));
        assert!(!holds("anything", ""));
        assert_eq!(without_clash("CT_2.25.9 (2).dcm"), "CT_2.25.9.dcm");
        assert_eq!(without_clash("Smith"), "Smith");
    }

    // @req-7.5 @unit: only the parts of a name that come from values are
    // checked: the patient folder against original names and IDs, and the
    // file name's UID, whole, against the replaced UIDs. The `2.25` root,
    // the modality, the study and series folders and the counter are not.
    #[test]
    fn only_the_parts_of_a_name_from_values_are_checked() {
        let forbidden = vec![
            ("2".to_owned(), "Patient ID"),
            ("CT".to_owned(), "Patient ID"),
            ("Smith".to_owned(), "Patient's Name"),
            ("1.2.3.4".to_owned(), "UID"),
        ];
        let path = |parts: &[&str]| parts.iter().collect::<PathBuf>();
        let clean = path(&["Patient", "Study 2", "Series 2 CT", "CT_2.25.2.dcm"]);
        assert_eq!(leaked(&clean, &forbidden), None);
        let counted = path(&["ANON", "Study 1", "Series 1 CT", "CT_000002 (2).dcm"]);
        assert_eq!(leaked(&counted, &forbidden), None);
        let id = path(&["2", "Study 1", "Series 1 CT", "CT_2.25.9.dcm"]);
        assert_eq!(leaked(&id, &forbidden), Some("Patient ID"));
        let name = path(&["SMITH-X", "Study 1", "Series 1 CT", "CT_2.25.9.dcm"]);
        assert_eq!(leaked(&name, &forbidden), Some("Patient's Name"));
        let uid = path(&["Patient", "Study 1", "Series 1 CT", "CT_1.2.3.4 (3).dcm"]);
        assert_eq!(leaked(&uid, &forbidden), Some("UID"));
        let part = path(&["Patient", "Study 1", "Series 1 CT", "CT_1.2.3.4.5.dcm"]);
        assert_eq!(leaked(&part, &forbidden), None, "another UID");
    }

    // @req-7.5 @unit: an original Patient ID of `2`, which every new UID's
    // `2.25.` root holds as a word, or the same as the modality, does not
    // stop a run.
    #[test]
    fn a_short_patient_id_does_not_stop_the_run() {
        for id in ["2", "25", "CT"] {
            let dir = SessionDir::empty("deid-run-short-id");
            let (_, mut ct) = corpus("good/ct-1.dcm");
            set(&mut ct, PATIENT_ID, id);
            let files = vec![run_file(0, "a.dcm", ct)];
            let outcome = run(
                input_of(&dir, files, DeidOptions::default()),
                &StdSaveFs,
                &AtomicBool::new(false),
            )
            .unwrap_or_else(|error| panic!("{id}: {}", error.reason));
            assert_eq!(outcome.written, 1, "{id}");
            let found: Vec<String> = tree(&dir.path("out"))
                .into_iter()
                .map(|(p, _)| relative_text(&p, &dir.path("out")))
                .collect();
            assert!(
                found[0].starts_with("Patient/Study 1/Series 1 CT/CT_2.25."),
                "{found:?}"
            );
        }
    }

    // @req-7.2 @req-7.5 @unit: the dialog's pseudonym never names a patient
    // folder the run refuses. With an original Patient ID of 0001,
    // ANON-0001 would hold it as a whole word, so the dialog opens with
    // ANON-0002; with the name part Anon, every ANON-nnnn would hold it, so
    // it opens with ANON0001. Either way the run with the dialog's defaults
    // writes the copies.
    #[test]
    fn the_dialogs_pseudonym_holds_no_original_value() {
        use test_corpus::PatientIdentity;
        let cases = [
            (
                "deid-run-pseudonym-id",
                PatientIdentity {
                    name: "SYNTHETIC^FIRST",
                    id: Some("0001"),
                    issuer: None,
                },
                "ANON-0002",
            ),
            (
                "deid-run-pseudonym-name",
                PatientIdentity {
                    name: "ANON^PATIENT",
                    id: Some("SYN-0007"),
                    issuer: None,
                },
                "ANON0001",
            ),
        ];
        for (name, identity, pseudonym) in cases {
            let dir = SessionDir::empty(name);
            test_corpus::write_files(
                test_corpus::patient_session(31, &test_corpus::SessionSpec::SMALL, &identity),
                &dir.path("patient"),
            )
            .unwrap();
            let input = dialog_input(&dir, |_| {});
            let typed = input.request.typed.get(&PATIENT_ID).cloned();
            let outcome = run(input, &StdSaveFs, &AtomicBool::new(false))
                .unwrap_or_else(|error| panic!("{name}: {}", error.reason));
            assert!(outcome.written > 0, "{name}");
            assert_eq!(typed.as_deref(), Some(pseudonym.as_bytes()), "{name}");
            assert_eq!(names(&dir.path("out")), [pseudonym], "{name}");
        }
    }

    // @req-7.5 @unit: a name that would hold an original value stops the
    // run before anything is written: here, a Patient ID typed the same as
    // the original, which names the patient folder.
    #[test]
    fn a_name_holding_an_original_value_stops_the_run() {
        let dir = SessionDir::new("deid-run-names");
        let (workspace, _) = opened(&[dir.path("patient")]);
        let original = text(&workspace.files()[0].file, PATIENT_ID);
        let mut input = dialog_input(&dir, |_| {});
        input
            .request
            .typed
            .insert(PATIENT_ID, original.into_bytes());
        let error = run(input, &StdSaveFs, &AtomicBool::new(false)).unwrap_err();
        // The folder named for the ID holds the original ID, and the parts
        // of the name it is made of.
        assert!(
            error.reason.contains("would hold an original Patient"),
            "{}",
            error.reason
        );
        assert_eq!(names(&dir.path("")), ["patient"], "nothing written");
    }

    /// The disk, failing the `fail`th call (from 0) of the step named
    /// `step`, and setting `cancel` at the `n`th call (from 0) of the step
    /// it names. It counts every step's calls.
    struct Flaky<'a> {
        step: &'static str,
        fail: usize,
        cancel: Option<(&'a AtomicBool, &'static str, usize)>,
        calls: std::cell::RefCell<HashMap<&'static str, usize>>,
    }

    impl Flaky<'_> {
        fn call(&self, step: &'static str) -> io::Result<()> {
            let mut calls = self.calls.borrow_mut();
            let count = calls.entry(step).or_default();
            let at = *count;
            *count += 1;
            if let Some((cancel, on, n)) = self.cancel
                && step == on
                && at == n
            {
                cancel.store(true, Ordering::SeqCst);
            }
            if step == self.step && at == self.fail {
                return Err(io::Error::other(format!("{step} failed")));
            }
            Ok(())
        }
    }

    impl SaveFs for Flaky<'_> {
        fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
            StdSaveFs.stamp(path)
        }
        fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
            StdSaveFs.list(dir)
        }
        fn exists(&self, path: &Path) -> bool {
            StdSaveFs.exists(path)
        }
        fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
            StdSaveFs.open_source(path)
        }
        fn write_temp(
            &self,
            temp: &Path,
            write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
        ) -> Result<(), WriteError> {
            self.call("write_temp").map_err(WriteError::Io)?;
            StdSaveFs.write_temp(temp, write)
        }
        fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
            self.call("create_dir_all")?;
            StdSaveFs.create_dir_all(dir)
        }
        fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.call("copy_backup")?;
            StdSaveFs.copy_backup(from, to)
        }
        fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
            self.call("swap")?;
            StdSaveFs.swap(temp, target)
        }
        fn remove_file(&self, path: &Path) -> io::Result<()> {
            StdSaveFs.remove_file(path)
        }
        fn remove_dir(&self, dir: &Path) -> io::Result<()> {
            StdSaveFs.remove_dir(dir)
        }
        fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
            self.call("read_back")?;
            StdSaveFs.read_back(path)
        }
        fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.call("write_journal")?;
            StdSaveFs.write_journal(path, bytes)
        }
        fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.call("write_private")?;
            StdSaveFs.write_private(path, bytes)
        }
        fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.call("write_new")?;
            StdSaveFs.write_new(path, bytes)
        }
        fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
            StdSaveFs.read_journal(path)
        }
        fn remove_journal(&self, path: &Path) -> io::Result<()> {
            StdSaveFs.remove_journal(path)
        }
    }

    // @req-7.5 @unit: a run that fails at any step that writes, or is
    // cancelled, leaves no output folder, no temporary file, no report and
    // no copy of it in the data folder; the originals are unchanged.
    #[test]
    fn a_failed_or_cancelled_run_leaves_nothing() {
        let dir = SessionDir::new("deid-run-atomic");
        let originals = tree(&dir.path("patient"));
        let input = dialog_input(&dir, |_| {});
        // How often each step is called by a run that succeeds.
        let counting = Flaky {
            step: "",
            fail: 0,
            cancel: None,
            calls: Default::default(),
        };
        run(input.clone(), &counting, &AtomicBool::new(false)).unwrap();
        let counts = counting.calls.borrow().clone();
        for name in names(&dir.path("")) {
            if name != "patient" {
                let path = dir.path(&name);
                let _ = std::fs::remove_dir_all(&path);
                let _ = std::fs::remove_file(&path);
            }
        }
        assert!(counts["swap"] > 2 && counts["write_new"] == 2 && counts["write_private"] == 1);
        let tried = Cell::new(0);
        for (&step, &count) in &counts {
            for fail in 0..count {
                let disk = Flaky {
                    step,
                    fail,
                    cancel: None,
                    calls: Default::default(),
                };
                let error = run(input.clone(), &disk, &AtomicBool::new(false))
                    .expect_err(&format!("{step} {fail}"));
                assert!(!error.cancelled);
                assert_eq!(left(&dir), ["patient"], "{step} {fail}: {}", error.reason);
                tried.set(tried.get() + 1);
            }
        }
        assert!(tried.get() > 10);

        // Cancelled partway, at every step that writes or moves a file:
        // while the report's temporary files or the copies are written or
        // moved in, and, at the last swap, once the report is in place but
        // before its copy is kept in the data folder. No temporary folder,
        // no temporary report file and no report in the data folder are
        // left.
        let mut cancelled = 0;
        for step in [
            "write_new",
            "create_dir_all",
            "write_temp",
            "write_journal",
            "swap",
        ] {
            for at in 0..counts.get(step).copied().unwrap_or(0) {
                let cancel = AtomicBool::new(false);
                let disk = Flaky {
                    step: "",
                    fail: 0,
                    cancel: Some((&cancel, step, at)),
                    calls: Default::default(),
                };
                let error = run(input.clone(), &disk, &cancel).unwrap_err();
                assert!(error.cancelled, "{step} {at}: {}", error.reason);
                assert_eq!(error.reason, CANCELLED);
                assert_eq!(left(&dir), ["patient"], "{step} {at}");
                cancelled += 1;
            }
        }
        assert!(cancelled > 4);
        // Cancelled before it starts.
        let error = run(input, &StdSaveFs, &AtomicBool::new(true)).unwrap_err();
        assert!(error.cancelled);
        assert_eq!(left(&dir), ["patient"]);
        assert_eq!(tree(&dir.path("patient")), originals);
    }

    /// The HNC_001-shaped patient (Feature F16, decision 2), its CT made
    /// small, in `dir/patient`, and a second patient in `dir/second`,
    /// opened: the workspace, its tree, and a selection of the whole HNC
    /// patient and the second patient's plan file.
    fn two_patients(dir: &SessionDir) -> (Workspace, PatientTree, sigiledit_model::BulkScope) {
        let spec = test_corpus::HncSpec {
            ct_slices: 6,
            image_size: 16,
            ..test_corpus::HncSpec::QUICK
        };
        test_corpus::write_files(
            test_corpus::hnc_session(test_corpus::DEFAULT_SEED, &spec),
            &dir.path("patient"),
        )
        .unwrap();
        test_corpus::write_files(
            test_corpus::patient_session(
                31,
                &test_corpus::SessionSpec::SMALL,
                &test_corpus::SECOND_PATIENT,
            ),
            &dir.path("second"),
        )
        .unwrap();
        let (workspace, tree) = opened(&[dir.path("patient"), dir.path("second")]);
        let hnc = sigiledit_model::BulkScope::Patient(tree.patients[0].key.clone()).files(&tree);
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap()
            .id;
        let mut files = hnc;
        files.push(plan);
        (workspace, tree, sigiledit_model::BulkScope::Files(files))
    }

    // Story 1044: a selection across two patients de-identifies every file
    // it covers, each patient as one of its own with a pseudonym of its
    // own, into one output folder with one change report; Patient Name and
    // Patient ID cannot be typed then. A cancel at any step that writes
    // leaves nothing behind.
    #[test]
    fn a_selection_across_patients_gives_each_patient_its_own_pseudonym() {
        let dir = SessionDir::empty("deid-run-two-patients");
        let (workspace, patients, selection) = two_patients(&dir);
        let mut state = DeidentifyState::new();
        let patient = current_patient(&patients, Some(&selection)).expect("a patient");
        assert_eq!(
            patient, patients.patients[0].key,
            "the first file's patient"
        );
        state.open(patient, Some(selection), &workspace, &patients, None);
        state.set_output_folder(dir.path("out"));
        assert_eq!(state.scope_index(), 1, "the selection is chosen first");
        assert!(state.spans_patients());
        state.update(&workspace);
        assert_eq!(state.files().len(), 6 + 1 + 3 + 3 + 1);
        assert_eq!(
            state.scopes()[1].text(),
            "Selected files · 9 series · 14 files · 2 patients"
        );
        assert_eq!(state.pseudonyms(), ["ANON-0001", "ANON-0002"]);
        // Patient Name and Patient ID show the pseudonyms, and take no text.
        let name_row = crate::deidentify::RowKind::Tag(PATIENT_NAME);
        assert!(state.read_only(name_row));
        assert_eq!(state.shown_value(name_row), "ANON-0001, ANON-0002");
        state.set_value(0, "TYPED");
        assert_eq!(state.shown_value(name_row), "ANON-0001, ANON-0002");
        assert!(!state.read_only(crate::deidentify::RowKind::Tag(0x0010_0030)));
        assert!(!state.can_save_values());
        assert_eq!(state.primary_text(), "Write 14 de-identified copies");
        state.update(&workspace);
        let mut input = state
            .start_run(&workspace, Some(&dir.path("data")))
            .expect("the run starts");
        (input.run, input.stamp) = now();

        // Cancelled partway at every step that writes or moves a file, or
        // before it starts: nothing is left.
        let counting = Flaky {
            step: "",
            fail: 0,
            cancel: None,
            calls: Default::default(),
        };
        let outcome = run(input.clone(), &counting, &AtomicBool::new(false)).unwrap();
        let counts = counting.calls.borrow().clone();
        for name in ["out", "out-report.json", "out-report.csv", "data"] {
            let _ = std::fs::remove_dir_all(dir.path(name));
            let _ = std::fs::remove_file(dir.path(name));
        }
        std::fs::create_dir_all(dir.path("data")).unwrap();
        assert_eq!(outcome.written, 14);
        for step in ["write_new", "create_dir_all", "write_temp", "swap"] {
            for at in 0..counts.get(step).copied().unwrap_or(0) {
                let cancel = AtomicBool::new(false);
                let disk = Flaky {
                    step: "",
                    fail: 0,
                    cancel: Some((&cancel, step, at)),
                    calls: Default::default(),
                };
                let error = run(input.clone(), &disk, &cancel).unwrap_err();
                assert!(error.cancelled, "{step} {at}: {}", error.reason);
                assert_eq!(left(&dir), ["patient", "second"], "{step} {at}");
            }
        }
        let error = run(input.clone(), &StdSaveFs, &AtomicBool::new(true)).unwrap_err();
        assert!(error.cancelled);
        assert_eq!(left(&dir), ["patient", "second"]);

        // Written: a folder for each patient, named for its pseudonym, and
        // every copy in it has that Patient ID and Patient's Name.
        let outcome = run(input, &StdSaveFs, &AtomicBool::new(false)).unwrap();
        assert_eq!(outcome.written, 14);
        assert!(outcome.refused.is_empty(), "{:?}", outcome.refused);
        assert_eq!(names(&dir.path("out")), ["ANON-0001", "ANON-0002"]);
        let mut per_folder: HashMap<String, usize> = HashMap::new();
        for (path, bytes) in tree(&dir.path("out")) {
            let folder = path
                .strip_prefix(dir.path("out"))
                .unwrap()
                .iter()
                .next()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let copy = parse_bytes(&bytes, LoadMode::Full).unwrap();
            assert_eq!(text(&copy, PATIENT_ID), folder);
            assert_eq!(text(&copy, PATIENT_NAME), folder);
            *per_folder.entry(folder).or_default() += 1;
        }
        assert_eq!(per_folder["ANON-0001"], 13);
        assert_eq!(per_folder["ANON-0002"], 1);
        // One report covers both, and its one copy is kept.
        assert_eq!(
            names(&dir.path("")),
            [
                "data",
                "out",
                "out-report.csv",
                "out-report.json",
                "patient",
                "second"
            ]
        );
        assert_eq!(names(&dir.path("data")).len(), 1);
        let report = std::fs::read_to_string(dir.path("out-report.csv")).unwrap();
        assert!(report.contains("ANON-0001/") && report.contains("ANON-0002/"));
    }

    // Story 1044: the values saved for the patient the dialog opened on are
    // that patient's only. While the scope spans patients they are left
    // out, offset and all, so no other patient's copies get them; with the
    // patient's own scope they are used again.
    #[test]
    fn saved_values_of_one_patient_are_not_used_across_patients() {
        const BIRTH_DATE: u32 = 0x0010_0030;
        let dir = SessionDir::empty("deid-run-saved-two-patients");
        let (workspace, patients, selection) = two_patients(&dir);
        let first = patients.patients[0].key.clone();
        let store = crate::deid_values::DeidValuesStore::in_data_dir(&dir.path("data"));
        let mut saved = crate::deid_values::SavedValues {
            offset: "+400 days".to_owned(),
            ..Default::default()
        };
        saved.insert(BIRTH_DATE, "19010101");
        store.save(&first, &saved).unwrap();

        let mut state = DeidentifyState::new();
        state.open(first, Some(selection), &workspace, &patients, Some(store));
        assert!(state.spans_patients());
        let birth_row = crate::deidentify::RowKind::Tag(BIRTH_DATE);
        let offset_row = crate::deidentify::RowKind::Offset;
        assert_eq!(state.shown_value(birth_row), "");
        assert_eq!(state.shown_value(offset_row), "");
        assert_eq!(state.note(birth_row), crate::deidentify::SAVED_FOR_ONE_NOTE);
        let request = state.request();
        assert!(
            !request.typed.contains_key(&BIRTH_DATE),
            "{:?}",
            request.typed
        );
        assert_ne!(request.offset, 400, "the random offset, not the saved one");

        state.set_output_folder(dir.path("out"));
        state.update(&workspace);
        let mut input = state
            .start_run(&workspace, Some(&dir.path("reports")))
            .expect("the run starts");
        (input.run, input.stamp) = now();
        let outcome = run(input, &StdSaveFs, &AtomicBool::new(false)).unwrap();
        assert_eq!(outcome.written, 14);
        for (path, bytes) in tree(&dir.path("out")) {
            let copy = parse_bytes(&bytes, LoadMode::Full).unwrap();
            assert_ne!(text(&copy, BIRTH_DATE), "19010101", "{}", path.display());
        }

        // A value typed across patients is used.
        let index = state.rows().iter().position(|&r| r == birth_row).unwrap();
        state.set_value(index, "19020202");
        assert_eq!(state.request().typed[&BIRTH_DATE], b"19020202".to_vec());

        // The patient's own scope uses the saved offset again.
        state.choose_scope(0);
        assert!(!state.spans_patients());
        assert_eq!(state.shown_value(offset_row), "+400 days");
        assert_eq!(state.request().offset, 400);
    }

    // Story 1044: a selection within one patient is de-identified as one
    // patient, as before: its typed Patient Name and Patient ID are used.
    #[test]
    fn a_selection_within_one_patient_keeps_the_values_typed() {
        let dir = SessionDir::empty("deid-run-one-patient");
        let (workspace, tree, _) = two_patients(&dir);
        let ct = tree.patients[0].studies[0].series[0].key.clone();
        let selection = sigiledit_model::BulkScope::Series(ct);
        let mut state = DeidentifyState::new();
        let patient = current_patient(&tree, Some(&selection)).unwrap();
        state.open(patient, Some(selection), &workspace, &tree, None);
        state.choose_scope(1);
        assert!(!state.spans_patients());
        assert!(state.pseudonyms().is_empty());
        let name_row = crate::deidentify::RowKind::Tag(PATIENT_NAME);
        assert!(!state.read_only(name_row));
        state.set_value(0, "TYPED");
        assert_eq!(state.shown_value(name_row), "TYPED");
        assert!(state.request().per_patient.is_empty());
        assert!(!state.scopes()[1].text().contains("patients"));
    }

    // @req-7.5 @unit: copies that would take one name, as two patients'
    // copies of one instance do once their IDs are emptied, each get their
    // own; with Retain UIDs, names are counted and hold no UID.
    #[test]
    fn copies_never_share_a_name_and_retained_uids_are_counted() {
        let dir = SessionDir::empty("deid-run-clash");
        let (_, ct) = corpus("good/ct-1.dcm");
        let mut other = ct.clone();
        set(&mut other, PATIENT_ID, "SYN-OTHER-0002");
        let files = vec![
            run_file(0, "a.dcm", ct.clone()),
            run_file(1, "b.dcm", other.clone()),
        ];
        let outcome = run(
            input_of(&dir, files, DeidOptions::default()),
            &StdSaveFs,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(outcome.written, 2);
        let copies: Vec<PathBuf> = tree(&dir.path("out")).into_iter().map(|(p, _)| p).collect();
        assert_eq!(copies.len(), 2);
        assert_eq!(copies[0].parent(), copies[1].parent(), "one folder");
        assert_ne!(copies[0], copies[1]);

        let dir = SessionDir::empty("deid-run-retain");
        let files = vec![
            run_file(0, "a.dcm", ct.clone()),
            run_file(1, "b.dcm", other),
        ];
        let options = DeidOptions {
            retain_uids: true,
            ..DeidOptions::default()
        };
        run(
            input_of(&dir, files, options),
            &StdSaveFs,
            &AtomicBool::new(false),
        )
        .unwrap();
        let sop = text(&ct, 0x0008_0018);
        let study = text(&ct, 0x0020_000D);
        let mut found: Vec<String> = tree(&dir.path("out"))
            .into_iter()
            .map(|(p, _)| relative_text(&p, &dir.path("out")))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                "Patient/Study 1/Series 1 CT/CT_000001.dcm",
                "Patient/Study 1/Series 1 CT/CT_000002.dcm"
            ]
        );
        assert!(
            found
                .iter()
                .all(|name| !name.contains(&sop) && !name.contains(&study))
        );
    }
}
