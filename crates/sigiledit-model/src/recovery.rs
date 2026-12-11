// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Recovering pending edits (requirement 9.7): the pending commands as a
//! [`RecoveryRecord`] the app autosaves, and [`Workspace::restore`], which
//! puts them back after a crash.
//!
//! - **What is recorded.** The pending commands, oldest first, each with its
//!   kind, source, changes, patients and description; and for each file
//!   they change, its [`Location`], its length and a fingerprint of the file
//!   as it was before its first change. Never a copy of a file: only the
//!   elements the commands change, as the commands hold them. What could be
//!   redone is not recorded.
//! - **The format.** Versioned JSON ([`RECOVERY_VERSION`]). Every byte
//!   value is a lowercase hex string. Each type of the command layer has a
//!   record of its own here, converted both ways by exhaustive `match`es,
//!   so a new command kind, change or value that is not recorded does not
//!   compile.
//! - **Reading it.** [`RecoveryRecord::from_json`] gives an error, never a
//!   panic, for anything it cannot use: bad JSON, another version, a file
//!   index out of range or a malformed hex value.
//! - **Restoring.** The app reopens [`RecoveryRecord::paths`] and then
//!   calls [`Workspace::restore`], which puts back each command whose files
//!   are open, unchanged since the record was written, and in the state each
//!   change expects. A command any of whose files is missing or changed, or
//!   that no longer matches, is not restored at all and is listed in the
//!   [`RestoreReport`]; nothing of it is left half made. Restored commands
//!   are pending like any other: they undo, redo and discard the same way.
//!
//! The model never reads the clock and writes nothing: the app writes the
//! record, and knows when.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sigiledit_dicom::{
    DataSet, DicomFile, Element, ElementPath, Fragment, HeaderForm, Item, Length, LoadMode,
    PathStep, PixelDataInfo, Sequence, Value, Vr,
};

use crate::commands::{Change, Command, CommandKind, Description, Line, Source};
use crate::tree::PatientKey;
use crate::workspace::{FileId, Location, Workspace};

/// The version of the record format this build writes and reads.
pub const RECOVERY_VERSION: u32 = 1;

/// The pending commands of a workspace, as autosaved for recovery.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryRecord {
    version: u32,
    files: Vec<FileRecord>,
    commands: Vec<CommandRecord>,
}

/// One file the recorded commands change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileRecord {
    location: LocationRecord,
    /// The length of the file when it was parsed.
    source_len: u64,
    /// [`fingerprint`] of the file before its first change.
    fingerprint: u64,
}

/// Why a recovery record could not be read. Nothing was restored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryError {
    /// It is not a record: bad or truncated JSON, a missing field, or a
    /// malformed hex value.
    Json(String),
    /// It was written by a build with another record format.
    Version(u32),
    /// A change names a file the record does not list.
    FileIndex(usize),
}

impl fmt::Display for RecoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecoveryError::Json(error) => write!(f, "the file is damaged ({error})"),
            RecoveryError::Version(version) => write!(
                f,
                "it was written by another version of SigilEdit (format {version})"
            ),
            RecoveryError::FileIndex(index) => {
                write!(f, "the file is damaged (it names file {index}, not listed)")
            }
        }
    }
}

impl std::error::Error for RecoveryError {}

/// What the *Recover unsaved edits* dialog says of a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoverySummary {
    /// The number of unsaved edits: the commands.
    pub edits: usize,
    /// The number of patients they touch; the *(no Patient ID)* group is
    /// not a patient and is not counted.
    pub patients: usize,
    /// One line per edit, oldest first: *‹title› · ‹place›*.
    pub lines: Vec<String>,
}

/// What [`Workspace::restore`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// How many commands were put back as pending changes.
    pub restored: usize,
    /// The commands that were not, oldest first, each with why.
    pub not_restored: Vec<NotRestored>,
}

/// One command that was not restored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotRestored {
    /// The command's line, as [`RecoverySummary::lines`] has it.
    pub line: String,
    /// Why.
    pub reason: NotRestoredReason,
}

/// Why a command was not restored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotRestoredReason {
    /// A file it changes is not open: moved, renamed or deleted. Holds the
    /// file's name.
    Missing(String),
    /// A file it changes is open but is not as it was: changed on disk, or
    /// already edited. Holds the file's name.
    Changed(String),
    /// Its files are as they were, but an element it changes is not as the
    /// command expects: an earlier command it builds on was not restored.
    NoLongerMatches,
}

impl fmt::Display for NotRestoredReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotRestoredReason::Missing(name) => write!(f, "{name} was not found"),
            NotRestoredReason::Changed(name) => write!(f, "{name} has changed"),
            NotRestoredReason::NoLongerMatches => f.write_str("the file no longer matches"),
        }
    }
}

impl RecoveryRecord {
    /// The record as JSON. Fails only when a path is not valid Unicode.
    pub fn to_json(&self) -> Result<String, RecoveryError> {
        serde_json::to_string(self).map_err(|error| RecoveryError::Json(error.to_string()))
    }

    /// The record in `text`, checked: see [`RecoveryError`]. Never panics.
    pub fn from_json(text: &str) -> Result<Self, RecoveryError> {
        /// Only the version, read first, so a record of another format is
        /// named as such rather than as damaged.
        #[derive(Deserialize)]
        struct Header {
            version: u32,
        }
        let header: Header =
            serde_json::from_str(text).map_err(|error| RecoveryError::Json(error.to_string()))?;
        if header.version != RECOVERY_VERSION {
            return Err(RecoveryError::Version(header.version));
        }
        let record: RecoveryRecord =
            serde_json::from_str(text).map_err(|error| RecoveryError::Json(error.to_string()))?;
        let files = record.files.len();
        for command in &record.commands {
            for change in &command.changes {
                let index = change.file();
                if index >= files {
                    return Err(RecoveryError::FileIndex(index));
                }
            }
        }
        Ok(record)
    }

    /// The paths to open again to restore the record: each disk file, and
    /// the archive of each zip entry, once each, in the record's order.
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut seen = BTreeSet::new();
        self.files
            .iter()
            .map(|file| match &file.location {
                LocationRecord::Disk { path } => path.clone(),
                LocationRecord::ZipEntry { archive, .. } => archive.clone(),
            })
            .filter(|path| seen.insert(path.clone()))
            .collect()
    }

    /// The number of edits and patients, and one line per edit.
    pub fn summary(&self) -> RecoverySummary {
        let patients: BTreeSet<&PatientRecord> = self
            .commands
            .iter()
            .flat_map(|command| &command.patients)
            .filter(|patient| matches!(patient, PatientRecord::Patient { .. }))
            .collect();
        RecoverySummary {
            edits: self.commands.len(),
            patients: patients.len(),
            lines: self.commands.iter().map(CommandRecord::line).collect(),
        }
    }
}

impl Workspace {
    /// The pending commands as a record to autosave, or `None` when nothing
    /// is pending. What could be redone is not recorded.
    pub fn recovery_record(&self) -> Option<RecoveryRecord> {
        let pending = self.pending();
        if pending.is_empty() {
            return None;
        }
        let mut index: BTreeMap<FileId, usize> = BTreeMap::new();
        let mut files = Vec::new();
        for change in pending.iter().flat_map(|command| &command.changes) {
            let id = change.file();
            if index.contains_key(&id) {
                continue;
            }
            let Some(open) = self.get(id) else {
                continue;
            };
            let original = self.original(id).unwrap_or(&open.file);
            index.insert(id, files.len());
            files.push(FileRecord {
                location: LocationRecord::of(&open.location),
                source_len: original.source_len,
                fingerprint: fingerprint(original),
            });
        }
        let commands = pending
            .iter()
            .map(|command| CommandRecord::of(command, &index))
            .collect();
        Some(RecoveryRecord {
            version: RECOVERY_VERSION,
            files,
            commands,
        })
    }

    /// Puts back the commands of `record` as pending changes, in order, on
    /// the files open now: call it once the record's
    /// [`paths`](RecoveryRecord::paths) are open. See the module's
    /// documentation for which commands are put back. What could be redone
    /// is cleared when any is. Nothing is written to disk.
    pub fn restore(&mut self, record: &RecoveryRecord) -> RestoreReport {
        let pending = self.pending_files();
        let files: Vec<Result<FileId, NotRestoredReason>> = record
            .files
            .iter()
            .map(|recorded| {
                let location = recorded.location.to_location();
                let name = location.file_name();
                let Some(open) = self.files().iter().find(|open| open.location == location) else {
                    return Err(NotRestoredReason::Missing(name));
                };
                let unchanged = !pending.contains(&open.id)
                    && open.file.source_len == recorded.source_len
                    && fingerprint(&open.file) == recorded.fingerprint;
                if unchanged {
                    Ok(open.id)
                } else {
                    Err(NotRestoredReason::Changed(name))
                }
            })
            .collect();

        let mut report = RestoreReport::default();
        for recorded in &record.commands {
            let line = recorded.line();
            let refused = recorded.changes.iter().find_map(|change| {
                match files.get(change.file()) {
                    Some(Ok(_)) => None,
                    Some(Err(reason)) => Some(reason.clone()),
                    // `from_json` checked every index; a record built
                    // otherwise is not trusted either.
                    None => Some(NotRestoredReason::NoLongerMatches),
                }
            });
            if let Some(reason) = refused {
                report.not_restored.push(NotRestored { line, reason });
                continue;
            }
            let ids = |index: usize| match files[index] {
                Ok(id) => id,
                Err(_) => unreachable!("checked above"),
            };
            let changes: Vec<Change> = recorded
                .changes
                .iter()
                .map(|change| change.to_change(&ids))
                .collect();
            if self.remake(&changes) {
                self.history.push_restored(Command {
                    kind: recorded.kind.to_kind(),
                    source: recorded.source.to_source(),
                    changes,
                    patients: recorded
                        .patients
                        .iter()
                        .map(PatientRecord::to_key)
                        .collect(),
                    description: recorded.description.to_description(),
                    tool: recorded.tool.clone(),
                });
                report.restored += 1;
            } else {
                report.not_restored.push(NotRestored {
                    line,
                    reason: NotRestoredReason::NoLongerMatches,
                });
            }
        }
        report
    }

    /// Makes `changes` again, in order, each only when its file is as it
    /// expects, keeping each file's untouched copy as
    /// [`Workspace::apply`] does. Returns whether all were made; when one
    /// cannot be, those made are put back and nothing is kept.
    pub(crate) fn remake(&mut self, changes: &[Change]) -> bool {
        let mut kept = Vec::new();
        for change in changes {
            let id = change.file();
            if !self.history.originals.contains_key(&id)
                && let Some(open) = self.get(id)
            {
                let file = open.file.clone();
                self.history.originals.insert(id, file);
                kept.push(id);
            }
        }
        for (done, change) in changes.iter().enumerate() {
            let made = match self.file_mut(change.file()) {
                Some(file) => change.matches(file) && change.reapply(file).is_ok(),
                None => false,
            };
            if !made {
                self.roll_back(&changes[..done], &kept);
                return false;
            }
        }
        true
    }
}

/// A stable 64-bit fingerprint of `file` as parsed: FNV-1a over its
/// preamble, every element of its meta and body (tag, VR, header form,
/// length, value, items and fragments), its Pixel Data's place and its
/// length. Stable across builds and platforms, unlike the standard
/// library's hasher. A hash, not a copy: nothing of the file can be read
/// back from it.
pub fn fingerprint(file: &DicomFile) -> u64 {
    let mut hash = Fnv::new();
    hash.bytes(&file.preamble);
    hash.data_set(&file.meta);
    hash.data_set(&file.body);
    match &file.pixel_data {
        None => hash.u8(0),
        Some(PixelDataInfo {
            tag,
            offset,
            length,
            encapsulated,
            scanned_length,
        }) => {
            hash.u8(1);
            hash.u32(*tag);
            hash.option_u64(*offset);
            hash.length(*length);
            hash.u8(u8::from(*encapsulated));
            hash.option_u64(*scanned_length);
        }
    }
    hash.u64(file.source_len);
    match &file.deflated_body {
        None => hash.u8(0),
        Some(bytes) => {
            hash.u8(1);
            hash.bytes(bytes);
        }
    }
    hash.u8(match file.mode {
        LoadMode::Full => 0,
        LoadMode::HeaderFirst => 1,
    });
    hash.0
}

/// 64-bit FNV-1a.
struct Fnv(u64);

impl Fnv {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    fn new() -> Self {
        Fnv(Self::OFFSET)
    }

    fn raw(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn u8(&mut self, value: u8) {
        self.raw(&[value]);
    }

    fn u32(&mut self, value: u32) {
        self.raw(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.raw(&value.to_le_bytes());
    }

    fn option_u64(&mut self, value: Option<u64>) {
        match value {
            None => self.u8(0),
            Some(value) => {
                self.u8(1);
                self.u64(value);
            }
        }
    }

    /// Bytes, after their count, so two runs of bytes never read as one.
    fn bytes(&mut self, bytes: &[u8]) {
        self.u64(bytes.len() as u64);
        self.raw(bytes);
    }

    fn length(&mut self, length: Length) {
        match length {
            Length::Defined(n) => {
                self.u8(0);
                self.u32(n);
            }
            Length::Undefined => self.u8(1),
        }
    }

    fn option_u32(&mut self, value: Option<u32>) {
        match value {
            None => self.u8(0),
            Some(value) => {
                self.u8(1);
                self.u32(value);
            }
        }
    }

    fn data_set(&mut self, data_set: &DataSet) {
        self.u64(data_set.elements.len() as u64);
        for element in &data_set.elements {
            self.element(element);
        }
    }

    fn element(&mut self, element: &Element) {
        self.u32(element.tag);
        self.raw(&element.vr.0);
        match element.form {
            HeaderForm::Implicit => self.u8(0),
            HeaderForm::Explicit16 => self.u8(1),
            HeaderForm::Explicit32 { reserved } => {
                self.u8(2);
                self.raw(&reserved);
            }
        }
        self.length(element.length);
        match &element.value {
            Value::Bytes(bytes) => {
                self.u8(0);
                self.bytes(bytes);
            }
            Value::Sequence(sequence) => {
                self.u8(1);
                self.option_u32(sequence.delimiter_length);
                self.u64(sequence.items.len() as u64);
                for item in &sequence.items {
                    self.length(item.length);
                    self.option_u32(item.delimiter_length);
                    self.data_set(&item.data_set);
                }
            }
            Value::Encapsulated {
                fragments,
                delimiter_length,
            } => {
                self.u8(2);
                self.u32(*delimiter_length);
                self.u64(fragments.len() as u64);
                for fragment in fragments {
                    self.u32(fragment.length);
                    self.bytes(&fragment.bytes);
                }
            }
            Value::NotLoaded => self.u8(3),
        }
        match &element.private_creator {
            None => self.u8(0),
            Some(creator) => {
                self.u8(1);
                self.bytes(creator.as_bytes());
            }
        }
        self.u64(element.offset);
    }
}

/// Byte values as lowercase hex strings, so a record stays compact and
/// readable as text.
mod hex {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        decode(&text).ok_or_else(|| D::Error::custom("a malformed hex value"))
    }

    pub(super) fn encode(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            text.push(char::from(DIGITS[usize::from(byte >> 4)]));
            text.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
        }
        text
    }

    /// The bytes of `text`, or `None` when it is not pairs of hex digits.
    pub(super) fn decode(text: &str) -> Option<Vec<u8>> {
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        let digit = |c: u8| char::from(c).to_digit(16).map(|d| d as u8);
        pairs
            .iter()
            .map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LocationRecord {
    Disk { path: PathBuf },
    ZipEntry { archive: PathBuf, entry: String },
}

impl LocationRecord {
    fn of(location: &Location) -> Self {
        match location {
            Location::Disk(path) => LocationRecord::Disk { path: path.clone() },
            Location::ZipEntry { archive, entry } => LocationRecord::ZipEntry {
                archive: archive.clone(),
                entry: entry.clone(),
            },
        }
    }

    fn to_location(&self) -> Location {
        match self {
            LocationRecord::Disk { path } => Location::Disk(path.clone()),
            LocationRecord::ZipEntry { archive, entry } => Location::ZipEntry {
                archive: archive.clone(),
                entry: entry.clone(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CommandRecord {
    kind: KindRecord,
    source: SourceRecord,
    changes: Vec<ChangeRecord>,
    patients: Vec<PatientRecord>,
    description: DescriptionRecord,
    /// The agent tool that made it; absent in records saved before tools
    /// were named, and for the user's own edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool: Option<String>,
}

impl CommandRecord {
    /// `command`, its files named by their index in `files`.
    fn of(command: &Command, files: &BTreeMap<FileId, usize>) -> Self {
        let index = |id: FileId| files.get(&id).copied().unwrap_or(usize::MAX);
        CommandRecord {
            kind: KindRecord::of(command.kind),
            source: SourceRecord::of(command.source),
            changes: command
                .changes
                .iter()
                .map(|change| ChangeRecord::of(change, &index))
                .collect(),
            patients: command.patients.iter().map(PatientRecord::of).collect(),
            description: DescriptionRecord::of(&command.description),
            tool: command.tool.clone(),
        }
    }

    /// Its line in the dialog: *‹title› · ‹place›*, or the title alone.
    fn line(&self) -> String {
        if self.description.place.is_empty() {
            self.description.title.clone()
        } else {
            format!("{} · {}", self.description.title, self.description.place)
        }
    }
}

/// A [`CommandKind`]. The conversions both ways are the exhaustive
/// `match`es that make a new command kind fail to compile until it is
/// recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum KindRecord {
    SetValue,
    DeleteElement,
    SwitchToUtf8,
    AddElement,
    AddPrivateElement,
    ItemAdd,
    ItemRemove,
    ItemMove,
    Paste,
    AddMissing,
    BulkEdit,
    FindReplace,
    MergePatients,
    SplitPatient,
    MoveToPatient,
    FollowUid,
    RegenerateUids,
    ScaleMu,
    SetAngle,
    EditArc,
    ShiftIsocenter,
    RenameStructure,
    RecolorStructure,
}

impl KindRecord {
    fn of(kind: CommandKind) -> Self {
        match kind {
            CommandKind::SetValue => KindRecord::SetValue,
            CommandKind::DeleteElement => KindRecord::DeleteElement,
            CommandKind::SwitchToUtf8 => KindRecord::SwitchToUtf8,
            CommandKind::AddElement => KindRecord::AddElement,
            CommandKind::AddPrivateElement => KindRecord::AddPrivateElement,
            CommandKind::ItemAdd => KindRecord::ItemAdd,
            CommandKind::ItemRemove => KindRecord::ItemRemove,
            CommandKind::ItemMove => KindRecord::ItemMove,
            CommandKind::Paste => KindRecord::Paste,
            CommandKind::AddMissing => KindRecord::AddMissing,
            CommandKind::BulkEdit => KindRecord::BulkEdit,
            CommandKind::FindReplace => KindRecord::FindReplace,
            CommandKind::MergePatients => KindRecord::MergePatients,
            CommandKind::SplitPatient => KindRecord::SplitPatient,
            CommandKind::MoveToPatient => KindRecord::MoveToPatient,
            CommandKind::FollowUid => KindRecord::FollowUid,
            CommandKind::RegenerateUids => KindRecord::RegenerateUids,
            CommandKind::ScaleMu => KindRecord::ScaleMu,
            CommandKind::SetAngle => KindRecord::SetAngle,
            CommandKind::EditArc => KindRecord::EditArc,
            CommandKind::ShiftIsocenter => KindRecord::ShiftIsocenter,
            CommandKind::RenameStructure => KindRecord::RenameStructure,
            CommandKind::RecolorStructure => KindRecord::RecolorStructure,
        }
    }

    fn to_kind(self) -> CommandKind {
        match self {
            KindRecord::SetValue => CommandKind::SetValue,
            KindRecord::DeleteElement => CommandKind::DeleteElement,
            KindRecord::SwitchToUtf8 => CommandKind::SwitchToUtf8,
            KindRecord::AddElement => CommandKind::AddElement,
            KindRecord::AddPrivateElement => CommandKind::AddPrivateElement,
            KindRecord::ItemAdd => CommandKind::ItemAdd,
            KindRecord::ItemRemove => CommandKind::ItemRemove,
            KindRecord::ItemMove => CommandKind::ItemMove,
            KindRecord::Paste => CommandKind::Paste,
            KindRecord::AddMissing => CommandKind::AddMissing,
            KindRecord::BulkEdit => CommandKind::BulkEdit,
            KindRecord::FindReplace => CommandKind::FindReplace,
            KindRecord::MergePatients => CommandKind::MergePatients,
            KindRecord::SplitPatient => CommandKind::SplitPatient,
            KindRecord::MoveToPatient => CommandKind::MoveToPatient,
            KindRecord::FollowUid => CommandKind::FollowUid,
            KindRecord::RegenerateUids => CommandKind::RegenerateUids,
            KindRecord::ScaleMu => CommandKind::ScaleMu,
            KindRecord::SetAngle => CommandKind::SetAngle,
            KindRecord::EditArc => CommandKind::EditArc,
            KindRecord::ShiftIsocenter => CommandKind::ShiftIsocenter,
            KindRecord::RenameStructure => CommandKind::RenameStructure,
            KindRecord::RecolorStructure => CommandKind::RecolorStructure,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SourceRecord {
    User,
    Agent,
}

impl SourceRecord {
    fn of(source: Source) -> Self {
        match source {
            Source::User => SourceRecord::User,
            Source::Agent => SourceRecord::Agent,
        }
    }

    fn to_source(self) -> Source {
        match self {
            SourceRecord::User => Source::User,
            SourceRecord::Agent => Source::Agent,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PatientRecord {
    Patient { id: String, issuer: String },
    NoPatientId,
}

impl PatientRecord {
    fn of(key: &PatientKey) -> Self {
        match key {
            PatientKey::Patient { id, issuer } => PatientRecord::Patient {
                id: id.clone(),
                issuer: issuer.clone(),
            },
            PatientKey::NoPatientId => PatientRecord::NoPatientId,
        }
    }

    fn to_key(&self) -> PatientKey {
        match self {
            PatientRecord::Patient { id, issuer } => PatientKey::Patient {
                id: id.clone(),
                issuer: issuer.clone(),
            },
            PatientRecord::NoPatientId => PatientKey::NoPatientId,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct DescriptionRecord {
    title: String,
    place: String,
    lines: Vec<LineRecord>,
}

/// A [`Line`]. The parts after `overridden` came later: a record written
/// without them gets them from `text` ([`LineRecord::to_line`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct LineRecord {
    text: String,
    overridden: bool,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    old: Option<String>,
    #[serde(default)]
    new: Option<String>,
}

impl LineRecord {
    fn of(line: &Line) -> Self {
        let Line {
            text,
            overridden,
            name,
            label,
            old,
            new,
        } = line;
        LineRecord {
            text: text.clone(),
            overridden: *overridden,
            name: Some(name.clone()),
            label: Some(label.clone()),
            old: Some(old.clone()),
            new: Some(new.clone()),
        }
    }

    /// The line, its parts taken from `text` where the record has none:
    /// the label is what follows any *‹file› · * and comes before the
    /// first *: *, the values are split at the last * → *, and the name is
    /// the label without its item place.
    fn to_line(&self) -> Line {
        let (head, values) = self.text.split_once(": ").unwrap_or((&self.text, ""));
        let label = head.split_once(" · ").map_or(head, |(_, label)| label);
        let (old, new) = values.rsplit_once(" → ").unwrap_or((values, ""));
        let name = match label
            .strip_suffix(']')
            .and_then(|rest| rest.rsplit_once(" ["))
        {
            Some((name, _)) => name,
            None => label,
        };
        Line {
            text: self.text.clone(),
            overridden: self.overridden,
            name: self.name.clone().unwrap_or_else(|| name.to_owned()),
            label: self.label.clone().unwrap_or_else(|| label.to_owned()),
            old: self.old.clone().unwrap_or_else(|| old.to_owned()),
            new: self.new.clone().unwrap_or_else(|| new.to_owned()),
        }
    }
}

impl DescriptionRecord {
    fn of(description: &Description) -> Self {
        let Description {
            title,
            place,
            lines,
        } = description;
        DescriptionRecord {
            title: title.clone(),
            place: place.clone(),
            lines: lines.iter().map(LineRecord::of).collect(),
        }
    }

    fn to_description(&self) -> Description {
        Description {
            title: self.title.clone(),
            place: self.place.clone(),
            lines: self.lines.iter().map(LineRecord::to_line).collect(),
        }
    }
}

/// A [`Change`], its file an index into [`RecoveryRecord`]'s files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
enum ChangeRecord {
    SetValue {
        file: usize,
        path: PathRecord,
        #[serde(with = "hex")]
        old: Vec<u8>,
        #[serde(with = "hex")]
        new: Vec<u8>,
        overridden: bool,
    },
    RemoveElement {
        file: usize,
        path: PathRecord,
        index: usize,
        element: ElementRecord,
    },
    InsertElement {
        file: usize,
        path: PathRecord,
        index: usize,
        element: ElementRecord,
    },
    InsertItem {
        file: usize,
        path: PathRecord,
        index: usize,
        item: ItemRecord,
    },
    RemoveItem {
        file: usize,
        path: PathRecord,
        index: usize,
        item: ItemRecord,
    },
    MoveItem {
        file: usize,
        path: PathRecord,
        from: usize,
        to: usize,
    },
}

impl ChangeRecord {
    fn of(change: &Change, file_index: &impl Fn(FileId) -> usize) -> Self {
        match change {
            Change::SetValue {
                file,
                path,
                old,
                new,
                overridden,
            } => ChangeRecord::SetValue {
                file: file_index(*file),
                path: PathRecord::of(path),
                old: old.clone(),
                new: new.clone(),
                overridden: *overridden,
            },
            Change::RemoveElement {
                file,
                path,
                index,
                element,
            } => ChangeRecord::RemoveElement {
                file: file_index(*file),
                path: PathRecord::of(path),
                index: *index,
                element: ElementRecord::of(element),
            },
            Change::InsertElement {
                file,
                path,
                index,
                element,
            } => ChangeRecord::InsertElement {
                file: file_index(*file),
                path: PathRecord::of(path),
                index: *index,
                element: ElementRecord::of(element),
            },
            Change::InsertItem {
                file,
                path,
                index,
                item,
            } => ChangeRecord::InsertItem {
                file: file_index(*file),
                path: PathRecord::of(path),
                index: *index,
                item: ItemRecord::of(item),
            },
            Change::RemoveItem {
                file,
                path,
                index,
                item,
            } => ChangeRecord::RemoveItem {
                file: file_index(*file),
                path: PathRecord::of(path),
                index: *index,
                item: ItemRecord::of(item),
            },
            Change::MoveItem {
                file,
                path,
                from,
                to,
            } => ChangeRecord::MoveItem {
                file: file_index(*file),
                path: PathRecord::of(path),
                from: *from,
                to: *to,
            },
        }
    }

    /// The file's index.
    fn file(&self) -> usize {
        match self {
            ChangeRecord::SetValue { file, .. }
            | ChangeRecord::RemoveElement { file, .. }
            | ChangeRecord::InsertElement { file, .. }
            | ChangeRecord::InsertItem { file, .. }
            | ChangeRecord::RemoveItem { file, .. }
            | ChangeRecord::MoveItem { file, .. } => *file,
        }
    }

    /// The change, its file index made an id by `file_id`.
    fn to_change(&self, file_id: &impl Fn(usize) -> FileId) -> Change {
        match self {
            ChangeRecord::SetValue {
                file,
                path,
                old,
                new,
                overridden,
            } => Change::SetValue {
                file: file_id(*file),
                path: path.to_path(),
                old: old.clone(),
                new: new.clone(),
                overridden: *overridden,
            },
            ChangeRecord::RemoveElement {
                file,
                path,
                index,
                element,
            } => Change::RemoveElement {
                file: file_id(*file),
                path: path.to_path(),
                index: *index,
                element: element.to_element(),
            },
            ChangeRecord::InsertElement {
                file,
                path,
                index,
                element,
            } => Change::InsertElement {
                file: file_id(*file),
                path: path.to_path(),
                index: *index,
                element: element.to_element(),
            },
            ChangeRecord::InsertItem {
                file,
                path,
                index,
                item,
            } => Change::InsertItem {
                file: file_id(*file),
                path: path.to_path(),
                index: *index,
                item: item.to_item(),
            },
            ChangeRecord::RemoveItem {
                file,
                path,
                index,
                item,
            } => Change::RemoveItem {
                file: file_id(*file),
                path: path.to_path(),
                index: *index,
                item: item.to_item(),
            },
            ChangeRecord::MoveItem {
                file,
                path,
                from,
                to,
            } => Change::MoveItem {
                file: file_id(*file),
                path: path.to_path(),
                from: *from,
                to: *to,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PathRecord {
    steps: Vec<StepRecord>,
    tag: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct StepRecord {
    sequence: u32,
    item: usize,
}

impl PathRecord {
    fn of(path: &ElementPath) -> Self {
        PathRecord {
            steps: path
                .steps
                .iter()
                .map(|PathStep { sequence, item }| StepRecord {
                    sequence: *sequence,
                    item: *item,
                })
                .collect(),
            tag: path.tag,
        }
    }

    fn to_path(&self) -> ElementPath {
        ElementPath::nested(
            self.steps
                .iter()
                .map(|StepRecord { sequence, item }| PathStep {
                    sequence: *sequence,
                    item: *item,
                })
                .collect(),
            self.tag,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ElementRecord {
    tag: u32,
    vr: [u8; 2],
    form: FormRecord,
    length: LengthRecord,
    value: ValueRecord,
    private_creator: Option<String>,
    offset: u64,
}

impl ElementRecord {
    fn of(element: &Element) -> Self {
        let Element {
            tag,
            vr,
            form,
            length,
            value,
            private_creator,
            offset,
        } = element;
        ElementRecord {
            tag: *tag,
            vr: vr.0,
            form: FormRecord::of(*form),
            length: LengthRecord::of(*length),
            value: ValueRecord::of(value),
            private_creator: private_creator.clone(),
            offset: *offset,
        }
    }

    fn to_element(&self) -> Element {
        Element {
            tag: self.tag,
            vr: Vr(self.vr),
            form: self.form.to_form(),
            length: self.length.to_length(),
            value: self.value.to_value(),
            private_creator: self.private_creator.clone(),
            offset: self.offset,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FormRecord {
    Implicit,
    Explicit16,
    Explicit32 { reserved: [u8; 2] },
}

impl FormRecord {
    fn of(form: HeaderForm) -> Self {
        match form {
            HeaderForm::Implicit => FormRecord::Implicit,
            HeaderForm::Explicit16 => FormRecord::Explicit16,
            HeaderForm::Explicit32 { reserved } => FormRecord::Explicit32 { reserved },
        }
    }

    fn to_form(self) -> HeaderForm {
        match self {
            FormRecord::Implicit => HeaderForm::Implicit,
            FormRecord::Explicit16 => HeaderForm::Explicit16,
            FormRecord::Explicit32 { reserved } => HeaderForm::Explicit32 { reserved },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LengthRecord {
    Defined(u32),
    Undefined,
}

impl LengthRecord {
    fn of(length: Length) -> Self {
        match length {
            Length::Defined(n) => LengthRecord::Defined(n),
            Length::Undefined => LengthRecord::Undefined,
        }
    }

    fn to_length(self) -> Length {
        match self {
            LengthRecord::Defined(n) => Length::Defined(n),
            LengthRecord::Undefined => Length::Undefined,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ValueRecord {
    Bytes(#[serde(with = "hex")] Vec<u8>),
    Sequence {
        items: Vec<ItemRecord>,
        delimiter_length: Option<u32>,
    },
    Encapsulated {
        fragments: Vec<FragmentRecord>,
        delimiter_length: u32,
    },
    NotLoaded,
}

impl ValueRecord {
    fn of(value: &Value) -> Self {
        match value {
            Value::Bytes(bytes) => ValueRecord::Bytes(bytes.clone()),
            Value::Sequence(Sequence {
                items,
                delimiter_length,
            }) => ValueRecord::Sequence {
                items: items.iter().map(ItemRecord::of).collect(),
                delimiter_length: *delimiter_length,
            },
            Value::Encapsulated {
                fragments,
                delimiter_length,
            } => ValueRecord::Encapsulated {
                fragments: fragments
                    .iter()
                    .map(|Fragment { length, bytes }| FragmentRecord {
                        length: *length,
                        bytes: bytes.clone(),
                    })
                    .collect(),
                delimiter_length: *delimiter_length,
            },
            Value::NotLoaded => ValueRecord::NotLoaded,
        }
    }

    fn to_value(&self) -> Value {
        match self {
            ValueRecord::Bytes(bytes) => Value::Bytes(bytes.clone()),
            ValueRecord::Sequence {
                items,
                delimiter_length,
            } => Value::Sequence(Sequence {
                items: items.iter().map(ItemRecord::to_item).collect(),
                delimiter_length: *delimiter_length,
            }),
            ValueRecord::Encapsulated {
                fragments,
                delimiter_length,
            } => Value::Encapsulated {
                fragments: fragments
                    .iter()
                    .map(|FragmentRecord { length, bytes }| Fragment {
                        length: *length,
                        bytes: bytes.clone(),
                    })
                    .collect(),
                delimiter_length: *delimiter_length,
            },
            ValueRecord::NotLoaded => Value::NotLoaded,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ItemRecord {
    length: LengthRecord,
    elements: Vec<ElementRecord>,
    delimiter_length: Option<u32>,
}

impl ItemRecord {
    fn of(item: &Item) -> Self {
        let Item {
            length,
            data_set,
            delimiter_length,
        } = item;
        ItemRecord {
            length: LengthRecord::of(*length),
            elements: data_set.elements.iter().map(ElementRecord::of).collect(),
            delimiter_length: *delimiter_length,
        }
    }

    fn to_item(&self) -> Item {
        Item {
            length: self.length.to_length(),
            data_set: DataSet {
                elements: self
                    .elements
                    .iter()
                    .map(ElementRecord::to_element)
                    .collect(),
            },
            delimiter_length: self.delimiter_length,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FragmentRecord {
    length: u32,
    #[serde(with = "hex")]
    bytes: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open::{LoadBatch, Loaded};
    use sigiledit_dicom::parse_bytes;

    const PATIENTS_NAME: u32 = 0x0010_0010;
    const INSTITUTION_NAME: u32 = 0x0008_0080;
    const STUDY_ID: u32 = 0x0020_0010;
    const BIRTH_DATE: u32 = 0x0010_0030;
    const BEAM_SEQUENCE: u32 = 0x300A_00B0;
    const INSTITUTION_ADDRESS: u32 = 0x0008_0081;

    fn corpus_bytes(name: &str) -> Vec<u8> {
        test_corpus::generate(test_corpus::DEFAULT_SEED)
            .files
            .into_iter()
            .find(|f| f.name == name)
            .expect("a corpus file")
            .bytes
    }

    fn parse(bytes: &[u8]) -> DicomFile {
        parse_bytes(bytes, LoadMode::HeaderFirst).expect("a good file")
    }

    /// Two CT slices and the plan, each at `/data/<name>`, as freshly opened.
    fn names() -> [(&'static str, &'static str); 3] {
        [
            ("ct-1.dcm", "good/ct-1.dcm"),
            ("ct-2.dcm", "good/ct-2.dcm"),
            ("rtplan.dcm", "good/rtplan.dcm"),
        ]
    }

    fn location(name: &str) -> Location {
        Location::Disk(PathBuf::from("/data").join(name))
    }

    /// A workspace holding the files `names` names, those listed in `skip`
    /// left out.
    fn workspace_without(skip: &[&str]) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: names()
                .into_iter()
                .filter(|(name, _)| !skip.contains(name))
                .map(|(name, corpus)| Loaded {
                    location: location(name),
                    file: parse(&corpus_bytes(corpus)),
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    fn workspace() -> Workspace {
        workspace_without(&[])
    }

    fn id_of(workspace: &Workspace, name: &str) -> FileId {
        workspace
            .files()
            .iter()
            .find(|f| f.location == location(name))
            .expect("an open file")
            .id
    }

    fn set(workspace: &mut Workspace, file: FileId, tag: u32, value: &str) -> Command {
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(file, ElementPath::top(tag), value)],
                Source::User,
            )
            .expect("the edit applies")
            .clone()
    }

    use crate::commands::Edit;

    /// A workspace with one command of each shape: a value set, a value set
    /// in two files, a deletion, an added element, an item added, moved and
    /// removed, all from the user but one from an agent.
    fn edited() -> Workspace {
        let mut workspace = workspace();
        let ct1 = id_of(&workspace, "ct-1.dcm");
        let ct2 = id_of(&workspace, "ct-2.dcm");
        let plan = id_of(&workspace, "rtplan.dcm");
        set(&mut workspace, ct1, PATIENTS_NAME, "FIRST^EDIT");
        workspace
            .apply(
                CommandKind::BulkEdit,
                vec![
                    Edit::set_value(ct1, ElementPath::top(INSTITUTION_NAME), "BOTH"),
                    Edit::set_value(ct2, ElementPath::top(INSTITUTION_NAME), "BOTH"),
                ],
                Source::Agent,
            )
            .unwrap();
        workspace
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(ct2, ElementPath::top(STUDY_ID))],
                Source::User,
            )
            .unwrap();
        workspace
            .apply(
                CommandKind::AddElement,
                vec![Edit::InsertElement {
                    file: ct2,
                    path: ElementPath::top(INSTITUTION_ADDRESS),
                    element: Element {
                        tag: INSTITUTION_ADDRESS,
                        vr: Vr(*b"ST"),
                        form: HeaderForm::Explicit16,
                        length: Length::Defined(0),
                        value: Value::Bytes(Vec::new()),
                        private_creator: None,
                        offset: 0,
                    },
                }],
                Source::User,
            )
            .unwrap();
        let beams = ElementPath::top(BEAM_SEQUENCE);
        workspace
            .apply(
                CommandKind::ItemAdd,
                vec![Edit::InsertItem {
                    file: plan,
                    sequence: beams.clone(),
                    index: 0,
                    item: Item {
                        length: Length::Undefined,
                        data_set: DataSet::default(),
                        delimiter_length: Some(0),
                    },
                }],
                Source::User,
            )
            .unwrap();
        workspace
            .apply(
                CommandKind::ItemMove,
                vec![Edit::MoveItem {
                    file: plan,
                    sequence: beams.clone(),
                    from: 0,
                    to: 1,
                }],
                Source::User,
            )
            .unwrap();
        workspace
            .apply(
                CommandKind::ItemRemove,
                vec![Edit::RemoveItem {
                    file: plan,
                    sequence: beams,
                    index: 0,
                }],
                Source::User,
            )
            .unwrap();
        workspace
    }

    fn files(workspace: &Workspace) -> Vec<(Location, DicomFile)> {
        let mut files: Vec<_> = workspace
            .files()
            .iter()
            .map(|f| (f.location.clone(), f.file.clone()))
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }

    /// The pending commands with each file named by its location, so two
    /// workspaces' commands compare whatever their ids.
    fn by_location(workspace: &Workspace) -> Vec<(Command, Vec<Location>)> {
        workspace
            .pending()
            .iter()
            .map(|command| {
                let locations = command
                    .changes
                    .iter()
                    .map(|change| workspace.get(change.file()).unwrap().location.clone())
                    .collect();
                let mut command = command.clone();
                for change in &mut command.changes {
                    set_file(change, FileId(0));
                }
                (command, locations)
            })
            .collect()
    }

    fn set_file(change: &mut Change, id: FileId) {
        match change {
            Change::SetValue { file, .. }
            | Change::RemoveElement { file, .. }
            | Change::InsertElement { file, .. }
            | Change::InsertItem { file, .. }
            | Change::RemoveItem { file, .. }
            | Change::MoveItem { file, .. } => *file = id,
        }
    }

    fn json_round_trip(record: &RecoveryRecord) -> RecoveryRecord {
        RecoveryRecord::from_json(&record.to_json().unwrap()).unwrap()
    }

    #[test]
    fn every_command_kind_round_trips() {
        let kinds = [
            CommandKind::SetValue,
            CommandKind::DeleteElement,
            CommandKind::SwitchToUtf8,
            CommandKind::AddElement,
            CommandKind::AddPrivateElement,
            CommandKind::ItemAdd,
            CommandKind::ItemRemove,
            CommandKind::ItemMove,
            CommandKind::Paste,
            CommandKind::AddMissing,
            CommandKind::BulkEdit,
            CommandKind::FindReplace,
            CommandKind::MergePatients,
            CommandKind::SplitPatient,
            CommandKind::MoveToPatient,
            CommandKind::FollowUid,
            CommandKind::RegenerateUids,
            CommandKind::ScaleMu,
            CommandKind::SetAngle,
            CommandKind::EditArc,
            CommandKind::ShiftIsocenter,
            CommandKind::RenameStructure,
            CommandKind::RecolorStructure,
        ];
        let records: Vec<KindRecord> = kinds.iter().map(|kind| KindRecord::of(*kind)).collect();
        let json = serde_json::to_string(&records).unwrap();
        let back: Vec<KindRecord> = serde_json::from_str(&json).unwrap();
        let back: Vec<CommandKind> = back.into_iter().map(KindRecord::to_kind).collect();
        assert_eq!(back, kinds);
        for source in [Source::User, Source::Agent] {
            assert_eq!(SourceRecord::of(source).to_source(), source);
        }
        for key in [
            PatientKey::NoPatientId,
            PatientKey::Patient {
                id: "SE-0001".to_owned(),
                issuer: "HOSP".to_owned(),
            },
        ] {
            assert_eq!(PatientRecord::of(&key).to_key(), key);
        }
    }

    fn element(value: Value, form: HeaderForm, length: Length) -> Element {
        Element {
            tag: 0x0009_1001,
            vr: Vr([0x00, 0xFF]),
            form,
            length,
            value,
            private_creator: Some("ACME 1.0".to_owned()),
            offset: 1234,
        }
    }

    #[test]
    fn every_change_value_form_and_length_round_trips_through_json() {
        let item = Item {
            length: Length::Defined(10),
            data_set: DataSet {
                elements: vec![element(
                    Value::Bytes(vec![0, 1, 0xAB, 0xFF]),
                    HeaderForm::Explicit16,
                    Length::Defined(4),
                )],
            },
            delimiter_length: None,
        };
        let values = [
            Value::Bytes(Vec::new()),
            Value::Bytes(b"ODD^NAME ".to_vec()),
            Value::Sequence(Sequence {
                items: vec![item.clone()],
                delimiter_length: Some(0),
            }),
            Value::Encapsulated {
                fragments: vec![
                    Fragment {
                        length: 0,
                        bytes: Vec::new(),
                    },
                    Fragment {
                        length: 2,
                        bytes: vec![0xDE, 0xAD],
                    },
                ],
                delimiter_length: 0,
            },
            Value::NotLoaded,
        ];
        let forms = [
            HeaderForm::Implicit,
            HeaderForm::Explicit16,
            HeaderForm::Explicit32 { reserved: [1, 2] },
        ];
        let lengths = [Length::Defined(7), Length::Undefined];
        let path = ElementPath::nested(
            vec![PathStep {
                sequence: BEAM_SEQUENCE,
                item: 2,
            }],
            0x300A_00C2,
        );
        let mut changes = Vec::new();
        for (n, value) in values.iter().enumerate() {
            let element = element(value.clone(), forms[n % 3], lengths[n % 2]);
            changes.push(Change::RemoveElement {
                file: FileId(3),
                path: path.clone(),
                index: n,
                element: element.clone(),
            });
            changes.push(Change::InsertElement {
                file: FileId(5),
                path: path.clone(),
                index: n,
                element,
            });
        }
        changes.extend([
            Change::SetValue {
                file: FileId(3),
                path: path.clone(),
                old: vec![0x00, 0x7F, 0x80],
                new: b"NEW".to_vec(),
                overridden: true,
            },
            Change::InsertItem {
                file: FileId(5),
                path: path.clone(),
                index: 1,
                item: item.clone(),
            },
            Change::RemoveItem {
                file: FileId(3),
                path: path.clone(),
                index: 0,
                item,
            },
            Change::MoveItem {
                file: FileId(5),
                path,
                from: 2,
                to: 1,
            },
        ]);
        let index = |id: FileId| if id == FileId(3) { 0 } else { 1 };
        let records: Vec<ChangeRecord> = changes
            .iter()
            .map(|change| ChangeRecord::of(change, &index))
            .collect();
        let json = serde_json::to_string(&records).unwrap();
        let back: Vec<ChangeRecord> = serde_json::from_str(&json).unwrap();
        let id = |index: usize| if index == 0 { FileId(3) } else { FileId(5) };
        let back: Vec<Change> = back.iter().map(|change| change.to_change(&id)).collect();
        assert_eq!(back, changes);
    }

    #[test]
    fn hex_round_trips_and_refuses_what_is_not_hex() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(hex::decode(&hex::encode(&bytes)), Some(bytes));
        assert_eq!(hex::encode(&[0xAB, 0x01]), "ab01");
        assert_eq!(hex::decode("AB01"), Some(vec![0xAB, 0x01]));
        assert_eq!(hex::decode(""), Some(Vec::new()));
        for bad in ["a", "zz", "0g", "é1", "+1"] {
            assert_eq!(hex::decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn nothing_pending_records_nothing() {
        let mut workspace = workspace();
        assert_eq!(workspace.recovery_record(), None);
        let ct1 = id_of(&workspace, "ct-1.dcm");
        set(&mut workspace, ct1, PATIENTS_NAME, "X");
        assert!(workspace.recovery_record().is_some());
        workspace.undo();
        assert_eq!(workspace.recovery_record(), None);
    }

    // @req-9.7: the record holds the commands and the files' locations,
    // never a copy of a file: no value the commands leave alone is in it.
    #[test]
    fn the_record_holds_the_commands_not_the_files() {
        let mut workspace = workspace();
        let ct1 = id_of(&workspace, "ct-1.dcm");
        let untouched = match &workspace
            .get(ct1)
            .unwrap()
            .file
            .body
            .get(BIRTH_DATE)
            .expect("a Patient's Birth Date")
            .value
        {
            Value::Bytes(bytes) => bytes.clone(),
            other => panic!("not a value: {other:?}"),
        };
        set(&mut workspace, ct1, PATIENTS_NAME, "RECORDED^NAME");
        let record = workspace.recovery_record().unwrap();
        let json = record.to_json().unwrap();
        assert!(json.contains(&hex::encode(b"RECORDED^NAME")));
        assert!(!json.contains(&hex::encode(&untouched)), "{json}");
        assert_eq!(record.files.len(), 1);
        assert_eq!(record.paths(), [PathBuf::from("/data").join("ct-1.dcm")]);
        assert_eq!(json_round_trip(&record), record);
    }

    // @req-12.8 @req-9.7 @unit: an agent's command keeps the tool that made
    // it through the record; a record saved before tools were named, with
    // no `tool`, still restores, naming none.
    #[test]
    fn the_agent_tool_round_trips_and_an_older_record_still_restores() {
        let mut before = workspace();
        let ct1 = id_of(&before, "ct-1.dcm");
        before
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ct1,
                    ElementPath::top(PATIENTS_NAME),
                    "AGENT^NAME",
                )],
                Source::Agent,
            )
            .unwrap();
        before.name_tool_of_last("set_element");
        let record = before.recovery_record().unwrap();
        let json = record.to_json().unwrap();
        assert!(json.contains("\"tool\":\"set_element\""), "{json}");
        let mut after = workspace();
        assert_eq!(after.restore(&json_round_trip(&record)).restored, 1);
        assert_eq!(after.pending()[0].tool.as_deref(), Some("set_element"));
        assert_eq!(after.pending()[0].source, Source::Agent);

        let older = json.replace(",\"tool\":\"set_element\"", "");
        assert!(!older.contains("tool"), "{older}");
        let mut restored = workspace();
        let report = restored.restore(&RecoveryRecord::from_json(&older).unwrap());
        assert_eq!(report.restored, 1);
        assert_eq!(restored.pending()[0].tool, None);
    }

    #[test]
    fn paths_name_each_file_or_archive_once() {
        let record = RecoveryRecord {
            version: RECOVERY_VERSION,
            files: [
                LocationRecord::Disk {
                    path: PathBuf::from("a.dcm"),
                },
                LocationRecord::ZipEntry {
                    archive: PathBuf::from("plan.zip"),
                    entry: "rt/plan.dcm".to_owned(),
                },
                LocationRecord::ZipEntry {
                    archive: PathBuf::from("plan.zip"),
                    entry: "rt/dose.dcm".to_owned(),
                },
            ]
            .into_iter()
            .map(|location| FileRecord {
                location,
                source_len: 0,
                fingerprint: 0,
            })
            .collect(),
            commands: Vec::new(),
        };
        assert_eq!(
            record.paths(),
            [PathBuf::from("a.dcm"), PathBuf::from("plan.zip")]
        );
        assert_eq!(json_round_trip(&record), record);
    }

    #[test]
    fn the_summary_counts_edits_and_patients_and_lists_each_edit() {
        let workspace = edited();
        let summary = workspace.recovery_record().unwrap().summary();
        assert_eq!(summary.edits, 7);
        assert_eq!(summary.patients, 1);
        assert_eq!(summary.lines.len(), 7);
        assert_eq!(summary.lines[0], "Set Patient's Name · CT");
        let pending = &workspace.pending()[1].description;
        assert_eq!(
            summary.lines[1],
            format!("{} · {}", pending.title, pending.place)
        );
    }

    #[test]
    fn the_fingerprint_follows_the_bytes() {
        let bytes = corpus_bytes("good/ct-1.dcm");
        assert_eq!(fingerprint(&parse(&bytes)), fingerprint(&parse(&bytes)));
        let mut changed = bytes.clone();
        changed[0] ^= 1;
        assert_ne!(fingerprint(&parse(&bytes)), fingerprint(&parse(&changed)));
        let other = parse(&corpus_bytes("good/ct-2.dcm"));
        assert_ne!(fingerprint(&parse(&bytes)), fingerprint(&other));
    }

    // @req-9.7: restoring into a fresh workspace on the same files gives
    // the same pending commands, in the same order, and the same files;
    // undone, they leave the files as opened.
    #[test]
    fn a_restore_puts_back_the_same_commands_in_order() {
        let before = edited();
        let record = json_round_trip(&before.recovery_record().unwrap());

        let mut after = workspace();
        let opened = files(&after);
        let report = after.restore(&record);
        assert_eq!(
            report,
            RestoreReport {
                restored: 7,
                not_restored: Vec::new()
            }
        );
        assert_eq!(by_location(&after), by_location(&before));
        assert_eq!(files(&after), files(&before));
        assert!(!after.can_redo());
        while after.undo().is_some() {}
        assert_eq!(files(&after), opened);
        // And they redo, and discard, like any pending command.
        while after.redo().is_some() {}
        assert_eq!(files(&after), files(&before));
        after.discard();
        assert_eq!(files(&after), opened);
    }

    // @req-9.7 @req-5.7: a restored MU scaling is a ScaleMu command again,
    // and its plan's dose is flagged stale, with no change to the record.
    #[test]
    fn a_restored_mu_scaling_still_flags_its_dose() {
        use crate::references::tests::workspace as rt_workspace;
        use crate::rt::mu::ScaleMode;
        use crate::stale::tests::{dose, plan};
        let files = || vec![plan("3.1"), dose("4.1", &["3.1"])];
        let mut before = rt_workspace(files());
        let p = before.files()[0].id;
        before
            .scale_mu(p, 0, ScaleMode::Factor(1.5), Source::User)
            .unwrap();
        let record = json_round_trip(&before.recovery_record().unwrap());
        let mut after = rt_workspace(files());
        assert!(crate::stale::stale_doses(&after).is_empty());
        assert_eq!(after.restore(&record).restored, 1);
        assert_eq!(after.pending()[0].kind, CommandKind::ScaleMu);
        assert_eq!(
            after.pending()[0].description.title,
            before.pending()[0].description.title
        );
        assert_eq!(
            crate::stale::stale_doses(&after),
            crate::stale::stale_doses(&before)
        );
        assert_eq!(crate::stale::stale_doses(&after).len(), 1);
    }

    /// Applies `edit` to a workspace of `files`, restores its recovery
    /// record, after a JSON round trip, into a fresh workspace of the same
    /// files, and checks that the one command comes back as `kind` with
    /// its title.
    fn assert_title_survives(
        files: impl Fn() -> Vec<sigiledit_dicom::DicomFile>,
        kind: CommandKind,
        edit: impl Fn(&mut Workspace, FileId),
    ) {
        use crate::references::tests::workspace as rt_workspace;
        let mut before = rt_workspace(files());
        let id = before.files()[0].id;
        edit(&mut before, id);
        assert_eq!(before.pending().len(), 1, "{kind:?}");
        assert_eq!(before.pending()[0].kind, kind);
        let record = json_round_trip(&before.recovery_record().unwrap());
        let mut after = rt_workspace(files());
        assert_eq!(after.restore(&record).restored, 1, "{kind:?}");
        assert_eq!(after.pending()[0].kind, kind);
        assert_eq!(
            after.pending()[0].description.title,
            before.pending()[0].description.title,
            "{kind:?}"
        );
        assert_eq!(after.files()[0].file, before.files()[0].file, "{kind:?}");
    }

    /// A photon plan of one static beam "A", holding its gantry,
    /// collimator and couch angles, and one arc "ARC", 0 to 20 clockwise.
    fn angle_files() -> Vec<sigiledit_dicom::DicomFile> {
        use crate::angle_edit::tests::{EMPTY, Point, angle_plan, arc, beam};
        let held = Point {
            gantry: Some("0"),
            collimator: Some("0"),
            couch: Some("0"),
            ..EMPTY
        };
        let mut arc = arc("ARC", 0.0, 10.0, 3, "CW");
        arc[0] = crate::tags::path::tests::text(0x300A_00C0, b"IS", b"2 ");
        vec![angle_plan("1.1", vec![beam("1", Some("A"), &[held]), arc])]
    }

    // @req-9.7 @req-5.5: every F12 command keeps its title through crash
    // recovery: MU scaling.
    #[test]
    fn a_restored_mu_scaling_keeps_its_title() {
        use crate::rt::mu::ScaleMode;
        assert_title_survives(
            || vec![crate::stale::tests::plan("3.1")],
            CommandKind::ScaleMu,
            |ws, plan| {
                ws.scale_mu(plan, 0, ScaleMode::Total(500.0), Source::User)
                    .unwrap();
            },
        );
    }

    // @req-9.7 @req-5.5: a gantry angle.
    #[test]
    fn a_restored_gantry_angle_keeps_its_title() {
        assert_title_survives(angle_files, CommandKind::SetAngle, |ws, plan| {
            ws.set_angle(plan, 0, crate::rt::angle::Angle::Gantry, 90.0, Source::User)
                .unwrap();
        });
    }

    // @req-9.7 @req-5.5: a collimator angle.
    #[test]
    fn a_restored_collimator_angle_keeps_its_title() {
        assert_title_survives(angle_files, CommandKind::SetAngle, |ws, plan| {
            ws.set_angle(
                plan,
                0,
                crate::rt::angle::Angle::Collimator,
                45.0,
                Source::User,
            )
            .unwrap();
        });
    }

    // @req-9.7 @req-5.5: a couch angle.
    #[test]
    fn a_restored_couch_angle_keeps_its_title() {
        assert_title_survives(angle_files, CommandKind::SetAngle, |ws, plan| {
            ws.set_angle(plan, 0, crate::rt::angle::Angle::Couch, 270.0, Source::User)
                .unwrap();
        });
    }

    // @req-9.7 @req-5.9: an arc rotated, its start moved, and its stop
    // moved.
    #[test]
    fn a_restored_arc_edit_keeps_its_title_for_each_choice() {
        use crate::rt::angle::ArcChoice;
        for choice in [ArcChoice::WholeArc, ArcChoice::Start, ArcChoice::Stop] {
            assert_title_survives(angle_files, CommandKind::EditArc, |ws, plan| {
                ws.edit_arc(plan, 1, 10.0, choice, Source::User).unwrap();
            });
        }
    }

    // @req-9.7 @req-5.8: an isocenter shift.
    #[test]
    fn a_restored_isocenter_shift_keeps_its_title() {
        use crate::isocenter_edit::tests::two_beams;
        assert_title_survives(
            || vec![two_beams("0\\0\\0", "-10\\25.5\\4")],
            CommandKind::ShiftIsocenter,
            |ws, plan| {
                ws.shift_isocenter(plan, [10.0, -5.0, 20.0], Source::User)
                    .unwrap();
            },
        );
    }

    // @req-9.7 @req-5.5: a structure renamed, its label with it.
    #[test]
    fn a_restored_rename_keeps_its_title() {
        assert_title_survives(
            || vec![crate::structure_edit::tests::three()],
            CommandKind::RenameStructure,
            |ws, file| {
                ws.rename_structure(file, "1", "PTV_7000", Source::User)
                    .unwrap();
            },
        );
    }

    // @req-9.7 @req-5.5: a structure recoloured.
    #[test]
    fn a_restored_recolour_keeps_its_title() {
        assert_title_survives(
            || vec![crate::structure_edit::tests::three()],
            CommandKind::RecolorStructure,
            |ws, file| {
                ws.recolor_structure(file, "2", [0, 128, 255], Source::User)
                    .unwrap();
            },
        );
    }

    // @req-9.7: a missing file's commands are listed, a command over two
    // files one of which is missing is not restored at all, and the rest
    // are.
    #[test]
    fn a_missing_file_leaves_out_only_its_commands() {
        let before = edited();
        let record = before.recovery_record().unwrap();
        let mut after = workspace_without(&["ct-2.dcm"]);
        let opened = files(&after);
        let report = after.restore(&record);
        assert_eq!(report.restored, 4);
        let reasons: Vec<&NotRestoredReason> =
            report.not_restored.iter().map(|n| &n.reason).collect();
        let missing = NotRestoredReason::Missing("ct-2.dcm".to_owned());
        assert_eq!(reasons, [&missing, &missing, &missing]);
        let summary = record.summary();
        assert_eq!(report.not_restored[0].line, summary.lines[1]);
        let kinds: Vec<CommandKind> = after.pending().iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [
                CommandKind::SetValue,
                CommandKind::ItemAdd,
                CommandKind::ItemMove,
                CommandKind::ItemRemove
            ]
        );
        // The two-file command left nothing behind in ct-1.dcm: only the
        // first command changed it.
        let ct1 = id_of(&after, "ct-1.dcm");
        let lines: Vec<&Command> = after
            .pending()
            .iter()
            .filter(|c| c.files().contains(&ct1))
            .collect();
        assert_eq!(lines.len(), 1);
        while after.undo().is_some() {}
        assert_eq!(files(&after), opened);
    }

    #[test]
    fn a_changed_file_is_not_restored() {
        let before = edited();
        let record = before.recovery_record().unwrap();
        // ct-2.dcm on disk now holds other bytes.
        let mut after = Workspace::new();
        after.add(LoadBatch {
            loaded: names()
                .into_iter()
                .map(|(name, corpus)| {
                    let mut bytes = corpus_bytes(corpus);
                    if name == "ct-2.dcm" {
                        bytes[3] ^= 0x55;
                    }
                    Loaded {
                        location: location(name),
                        file: parse(&bytes),
                        bytes: None,
                        stamp: None,
                    }
                })
                .collect(),
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        let report = after.restore(&record);
        assert_eq!(report.restored, 4);
        assert!(
            report
                .not_restored
                .iter()
                .all(|n| n.reason == NotRestoredReason::Changed("ct-2.dcm".to_owned()))
        );

        // So is a file that already has pending edits.
        let mut edited_first = workspace();
        let ct1 = id_of(&edited_first, "ct-1.dcm");
        set(&mut edited_first, ct1, PATIENTS_NAME, "ALREADY");
        let report = edited_first.restore(&record);
        assert_eq!(
            report.not_restored[0].reason,
            NotRestoredReason::Changed("ct-1.dcm".to_owned())
        );
    }

    // @req-9.7: a command that built on one not restored no longer matches
    // and is listed, not half made.
    #[test]
    fn a_command_that_no_longer_matches_is_listed() {
        let mut before = workspace();
        let ct1 = id_of(&before, "ct-1.dcm");
        let ct2 = id_of(&before, "ct-2.dcm");
        set(&mut before, ct1, PATIENTS_NAME, "ONE");
        set(&mut before, ct2, PATIENTS_NAME, "TWO");
        set(&mut before, ct1, PATIENTS_NAME, "THREE");
        let mut record = before.recovery_record().unwrap();
        // Drop the first command: the third expects "ONE" and finds the
        // name as opened.
        record.commands.remove(0);
        let mut after = workspace();
        let opened = files(&after);
        let report = after.restore(&record);
        assert_eq!(report.restored, 1);
        assert_eq!(
            report.not_restored,
            [NotRestored {
                line: "Set Patient's Name · CT".to_owned(),
                reason: NotRestoredReason::NoLongerMatches,
            }]
        );
        let ct1_after = id_of(&after, "ct-1.dcm");
        assert!(after.original(ct1_after).is_none());
        let ct1_file = |w: &Workspace| w.get(id_of(w, "ct-1.dcm")).unwrap().file.clone();
        assert_eq!(ct1_file(&after), opened[0].1);
    }

    #[test]
    fn each_change_matches_only_the_state_it_expects() {
        let mut workspace = edited();
        let changes: Vec<Change> = workspace
            .pending()
            .iter()
            .flat_map(|c| c.changes.clone())
            .collect();
        // After the commands, no change matches its file but the move,
        // whose items are still there; undone, each matches before it is
        // made again.
        let file_of = |w: &Workspace, c: &Change| w.get(c.file()).unwrap().file.clone();
        for change in &changes {
            let matches_after = change.matches(&file_of(&workspace, change));
            match change {
                Change::MoveItem { .. } | Change::InsertItem { .. } => {
                    assert!(matches_after, "{change:?}")
                }
                _ => assert!(!matches_after, "{change:?}"),
            }
        }
        while workspace.undo().is_some() {}
        let mut expected = 0;
        while let Some(command) = workspace.redo() {
            let command = command.clone();
            workspace.undo();
            for change in &command.changes {
                assert!(change.matches(&file_of(&workspace, change)), "{change:?}");
                expected += 1;
            }
            workspace.redo();
        }
        assert_eq!(expected, changes.len());
        // A move past the items, an insert past them, and a removal of an
        // item that is not the one recorded do not match.
        let plan = workspace
            .pending()
            .iter()
            .flat_map(|c| &c.changes)
            .find(|c| matches!(c, Change::MoveItem { .. }))
            .unwrap()
            .clone();
        let Change::MoveItem { file, path, .. } = plan else {
            unreachable!()
        };
        let plan_file = workspace.get(file).unwrap().file.clone();
        let count = match &plan_file.body.get(BEAM_SEQUENCE).unwrap().value {
            Value::Sequence(sequence) => sequence.items.len(),
            _ => unreachable!(),
        };
        for change in [
            Change::MoveItem {
                file,
                path: path.clone(),
                from: count,
                to: 0,
            },
            Change::InsertItem {
                file,
                path: path.clone(),
                index: count + 1,
                item: Item {
                    length: Length::Undefined,
                    data_set: DataSet::default(),
                    delimiter_length: Some(0),
                },
            },
            Change::RemoveItem {
                file,
                path: path.clone(),
                index: 0,
                item: Item {
                    length: Length::Defined(0),
                    data_set: DataSet::default(),
                    delimiter_length: None,
                },
            },
            Change::InsertItem {
                file,
                path: ElementPath::top(PATIENTS_NAME),
                index: 0,
                item: Item {
                    length: Length::Undefined,
                    data_set: DataSet::default(),
                    delimiter_length: Some(0),
                },
            },
        ] {
            assert!(!change.matches(&plan_file), "{change:?}");
        }
    }

    // @req-9.7: a record that cannot be read is an error, never a panic.
    #[test]
    fn a_record_that_cannot_be_read_is_an_error() {
        let good = edited().recovery_record().unwrap().to_json().unwrap();
        for bad in [
            "",
            "garbage",
            "{}",
            "[1, 2, 3]",
            &good[..good.len() / 2],
            r#"{"version": 1}"#,
            r#"{"version": -1, "files": [], "commands": []}"#,
        ] {
            assert!(
                matches!(RecoveryRecord::from_json(bad), Err(RecoveryError::Json(_))),
                "{bad}"
            );
        }
        let newer = good.replacen(r#""version":1"#, r#""version":2"#, 1);
        assert_eq!(
            RecoveryRecord::from_json(&newer),
            Err(RecoveryError::Version(2))
        );
        let out_of_range = good.replacen(r#""file":0"#, r#""file":9"#, 1);
        assert_ne!(out_of_range, good);
        assert_eq!(
            RecoveryRecord::from_json(&out_of_range),
            Err(RecoveryError::FileIndex(9))
        );
        let first_hex = good.find(r#""old":""#).unwrap() + r#""old":""#.len();
        let mut bad_hex = good.clone();
        bad_hex.replace_range(first_hex..first_hex + 1, "z");
        assert!(matches!(
            RecoveryRecord::from_json(&bad_hex),
            Err(RecoveryError::Json(error)) if error.contains("hex")
        ));
        assert!(RecoveryRecord::from_json(&good).is_ok());
        for error in [
            RecoveryError::Json("x".to_owned()),
            RecoveryError::Version(2),
            RecoveryError::FileIndex(9),
        ] {
            assert!(!error.to_string().is_empty());
        }
    }

    // @req-9.5: a record written before a line kept its parts gets them
    // from its text, so a restored command's change log reads as its lines.
    #[test]
    fn a_line_without_its_parts_gets_them_from_its_text() {
        let old = |text: &str| LineRecord {
            text: text.to_owned(),
            overridden: false,
            name: None,
            label: None,
            old: None,
            new: None,
        };
        let line = old("ct-1.dcm · Gantry Angle [beam 1, cp 1]: 0 → 90").to_line();
        assert_eq!(line.label, "Gantry Angle [beam 1, cp 1]");
        assert_eq!(line.name, "Gantry Angle");
        assert_eq!((line.old.as_str(), line.new.as_str()), ("0", "90"));
        let line = old("Station Name: A → B → C").to_line();
        assert_eq!(line.label, "Station Name");
        assert_eq!(line.name, "Station Name");
        assert_eq!((line.old.as_str(), line.new.as_str()), ("A → B", "C"));

        let json = r#"{"text": "Institution Name: (absent) → X", "overridden": true}"#;
        let record: LineRecord = serde_json::from_str(json).unwrap();
        let line = record.to_line();
        assert_eq!(line.old, crate::diff::ABSENT);
        assert_eq!(line.new, "X");
        assert!(line.overridden);
        // A line written now keeps its parts as they were.
        let kept = Line {
            label: "Kept".to_owned(),
            ..line.clone()
        };
        assert_eq!(LineRecord::of(&kept).to_line(), kept);
    }

    #[test]
    fn reasons_read_as_text() {
        assert_eq!(
            NotRestoredReason::Missing("a.dcm".to_owned()).to_string(),
            "a.dcm was not found"
        );
        assert_eq!(
            NotRestoredReason::Changed("a.dcm".to_owned()).to_string(),
            "a.dcm has changed"
        );
        assert_eq!(
            NotRestoredReason::NoLongerMatches.to_string(),
            "the file no longer matches"
        );
    }
}
