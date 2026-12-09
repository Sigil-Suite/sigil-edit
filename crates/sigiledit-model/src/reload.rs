// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A file read again from disk, for the save (requirement 9.1).
//!
//! - [`Workspace::reload_file`] is *Reload and re-apply edits*: the file
//!   changed on disk since it was opened, so it is read again, and the
//!   pending commands are put back on the new content, in order. A command
//!   that no longer fits is dropped whole, and listed; one that builds on a
//!   dropped command no longer fits either. What could be redone is
//!   cleared.
//! - [`Workspace::reload_saved`] takes in a file the save just wrote: its
//!   new length, from which the next save copies Pixel Data, and its new
//!   stamp, so SigilEdit's own write is never taken for a change on disk.
//!   The history is not touched: the save clears it.
//!
//! Both read the file header-first, as an open does, and leave the
//! workspace as it was when the file cannot be read. Nothing is written.

use std::fmt;
use std::path::Path;

use sigiledit_dicom::{DicomFile, LoadMode};

use crate::commands::Command;
use crate::open::{FileSource, FileStamp, OpenSkipReason};
use crate::workspace::{FileId, Location, Workspace};

/// What [`Workspace::reload_file`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReloadReport {
    /// The commands that no longer fit the file read again, oldest first,
    /// each as *‹title› · ‹place›*: dropped, and no longer pending.
    pub dropped: Vec<String>,
}

/// Why a file was not read again. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadError {
    /// No open file has the id.
    NotOpen(FileId),
    /// The file is an entry of a zip archive, which is never read again
    /// from disk.
    NotOnDisk(String),
    /// The file did not read: gone, unreadable, or no longer a Part 10
    /// file. Holds the file's name and why.
    Unreadable(String, OpenSkipReason),
}

impl fmt::Display for ReloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReloadError::NotOpen(file) => write!(f, "file {} is not open", file.0),
            ReloadError::NotOnDisk(name) => {
                write!(f, "{name} was opened from a zip archive")
            }
            ReloadError::Unreadable(name, reason) => {
                write!(f, "{name} could not be read again: {reason}")
            }
        }
    }
}

impl std::error::Error for ReloadError {}

/// A command's line, as the recovery summary writes it: *‹title› ·
/// ‹place›*, or the title alone.
fn line(command: &Command) -> String {
    let description = &command.description;
    if description.place.is_empty() {
        description.title.clone()
    } else {
        format!("{} · {}", description.title, description.place)
    }
}

/// The disk file at `path` read again header-first, and its stamp, taken
/// before it is parsed.
fn read_again(path: &Path, fs: &dyn FileSource) -> Result<(DicomFile, FileStamp), OpenSkipReason> {
    let stamp = fs.stamp(path).map_err(|_| OpenSkipReason::CouldNotRead)?;
    let source = fs.open(path).map_err(|_| OpenSkipReason::CouldNotRead)?;
    let file = sigiledit_dicom::parse(source, LoadMode::HeaderFirst)?;
    Ok((file, stamp))
}

impl Workspace {
    /// The open disk file `id` read again from `fs`, and its stamp.
    fn read_open_file(
        &self,
        id: FileId,
        fs: &dyn FileSource,
    ) -> Result<(DicomFile, FileStamp), ReloadError> {
        let open = self.get(id).ok_or(ReloadError::NotOpen(id))?;
        let name = open.location.file_name();
        let Location::Disk(path) = &open.location else {
            return Err(ReloadError::NotOnDisk(name));
        };
        read_again(path, fs).map_err(|reason| ReloadError::Unreadable(name, reason))
    }

    /// *Reload and re-apply edits*: reads the open file `id` again from
    /// `fs`, and puts the pending commands back, in order, on the files as
    /// they are now: every other file as it was opened, and `id` as read
    /// again. A command that no longer fits is dropped whole and listed in
    /// the report. What could be redone is cleared. When the file does not
    /// read, nothing changes.
    pub fn reload_file(
        &mut self,
        id: FileId,
        fs: &dyn FileSource,
    ) -> Result<ReloadReport, ReloadError> {
        let (file, stamp) = self.read_open_file(id, fs)?;
        let commands: Vec<Command> = self.pending().to_vec();
        self.discard();
        let open = self.open_file_mut(id).ok_or(ReloadError::NotOpen(id))?;
        open.file = file;
        open.stamp = Some(stamp);
        let mut report = ReloadReport::default();
        for command in commands {
            if self.remake(&command.changes) {
                self.history.push_restored(command);
            } else {
                report.dropped.push(line(&command));
            }
        }
        Ok(report)
    }

    /// Takes in the open file `id` just saved: reads it again from `fs`
    /// and puts it, and its stamp, in place of the model. The history is
    /// not touched; the save clears it next. When the file does not read,
    /// nothing changes.
    pub fn reload_saved(&mut self, id: FileId, fs: &dyn FileSource) -> Result<(), ReloadError> {
        let (file, stamp) = self.read_open_file(id, fs)?;
        let open = self.open_file_mut(id).ok_or(ReloadError::NotOpen(id))?;
        open.file = file;
        open.stamp = Some(stamp);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::{self, Cursor};
    use std::path::PathBuf;
    use std::sync::Mutex;

    use sigiledit_dicom::{ElementPath, Value};
    use test_corpus::{DEFAULT_SEED, SessionSpec};

    use crate::commands::{CommandKind, Edit, Source as EditSource};
    use crate::open::{EntryKind, Source};

    /// (0008,103E) Series Description.
    const SERIES_DESCRIPTION: u32 = 0x0008_103E;
    /// (0010,0010) Patient's Name.
    const PATIENTS_NAME: u32 = 0x0010_0010;

    /// An in-memory disk the test can change between reads.
    #[derive(Default)]
    struct Disk(Mutex<BTreeMap<PathBuf, Vec<u8>>>);

    impl Disk {
        fn put(&self, path: &Path, bytes: Vec<u8>) {
            self.0.lock().unwrap().insert(path.to_path_buf(), bytes);
        }

        fn bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.0
                .lock()
                .unwrap()
                .get(path)
                .cloned()
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }

        fn remove(&self, path: &Path) {
            self.0.lock().unwrap().remove(path);
        }
    }

    impl FileSource for Disk {
        fn kind(&self, path: &Path) -> io::Result<EntryKind> {
            let files = self.0.lock().unwrap();
            if files.contains_key(path) {
                Ok(EntryKind::File)
            } else if files.keys().any(|file| file.starts_with(path)) {
                Ok(EntryKind::Folder)
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        }

        fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
            let files = self.0.lock().unwrap();
            let mut entries: Vec<PathBuf> = files
                .keys()
                .filter_map(|file| {
                    let rest = file.strip_prefix(dir).ok()?;
                    let first = rest.components().next()?;
                    Some(dir.join(first))
                })
                .collect();
            entries.dedup();
            Ok(entries)
        }

        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.bytes(path)
        }

        fn open(&self, path: &Path) -> io::Result<Box<dyn Source>> {
            Ok(Box::new(Cursor::new(self.bytes(path)?)))
        }

        fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
            Ok(path.to_path_buf())
        }

        fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
            Ok(FileStamp {
                len: self.bytes(path)?.len() as u64,
                modified: None,
            })
        }
    }

    /// The small session on a disk under `/p`, opened.
    fn opened() -> (Disk, Workspace) {
        let disk = Disk::default();
        for file in test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL) {
            disk.put(&Path::new("/p").join(&file.name), file.bytes);
        }
        let mut workspace = Workspace::new();
        workspace.open(&[PathBuf::from("/p")], &disk);
        (disk, workspace)
    }

    fn id(workspace: &Workspace, name: &str) -> FileId {
        workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == name)
            .unwrap_or_else(|| panic!("{name} is open"))
            .id
    }

    fn path(name: &str) -> PathBuf {
        Path::new("/p").join("ct").join(name)
    }

    /// `bytes` with the element `tag` set to `value`, written whole.
    fn changed(bytes: &[u8], tag: u32, value: &str) -> Vec<u8> {
        let mut file = sigiledit_dicom::parse_bytes(bytes, LoadMode::Full).unwrap();
        file.set_value(&ElementPath::top(tag), value.as_bytes().to_vec())
            .unwrap();
        let mut out = Vec::new();
        file.write(&mut out, None).unwrap();
        out
    }

    fn set(workspace: &mut Workspace, edits: Vec<Edit>) {
        workspace
            .apply(CommandKind::SetValue, edits, EditSource::User)
            .unwrap();
    }

    fn value(workspace: &Workspace, id: FileId, tag: u32) -> String {
        match &workspace.get(id).unwrap().file.body.get(tag).unwrap().value {
            Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
            _ => panic!("a value"),
        }
    }

    #[test]
    fn a_disk_file_is_stamped_and_reload_keeps_the_commands_that_fit() {
        let (disk, mut workspace) = opened();
        let ct1 = id(&workspace, "ct-001.dcm");
        let ct2 = id(&workspace, "ct-002.dcm");
        let original = disk.bytes(&path("ct-001.dcm")).unwrap();
        assert_eq!(
            workspace.get(ct1).unwrap().stamp,
            Some(FileStamp {
                len: original.len() as u64,
                modified: None
            })
        );
        set(
            &mut workspace,
            vec![Edit::set_value(
                ct1,
                ElementPath::top(PATIENTS_NAME),
                "FIRST",
            )],
        );
        set(
            &mut workspace,
            vec![
                Edit::set_value(ct1, ElementPath::top(0x0010_0020), "OTHER"),
                Edit::set_value(ct2, ElementPath::top(0x0010_0020), "OTHER"),
            ],
        );
        workspace.undo();

        // Another program sets Series Description, which no command touches.
        let on_disk = changed(&original, SERIES_DESCRIPTION, "ELSEWHERE");
        disk.put(&path("ct-001.dcm"), on_disk.clone());
        let before = workspace.revision();
        let report = workspace.reload_file(ct1, &disk).unwrap();
        // A file read again, its edits put back, is a new revision.
        assert!(workspace.revision() > before);
        assert!(workspace.file_revision(ct1).unwrap() > before);
        assert!(report.dropped.is_empty());
        assert_eq!(workspace.pending().len(), 1);
        assert!(!workspace.can_redo(), "redo is cleared");
        assert_eq!(value(&workspace, ct1, SERIES_DESCRIPTION), "ELSEWHERE");
        assert_eq!(value(&workspace, ct1, PATIENTS_NAME), "FIRST");
        let open = workspace.get(ct1).unwrap();
        assert_eq!(open.file.source_len, on_disk.len() as u64);
        assert_eq!(open.stamp.unwrap().len, on_disk.len() as u64);
        // Undo goes back to the file as read again.
        workspace.undo();
        assert_ne!(value(&workspace, ct1, PATIENTS_NAME), "FIRST");
        assert_eq!(value(&workspace, ct1, SERIES_DESCRIPTION), "ELSEWHERE");
    }

    #[test]
    fn a_command_that_no_longer_fits_is_dropped_whole_with_those_built_on_it() {
        let (disk, mut workspace) = opened();
        let ct1 = id(&workspace, "ct-001.dcm");
        let ct2 = id(&workspace, "ct-002.dcm");
        let ct2_before = workspace.get(ct2).unwrap().file.clone();
        // A command over two files, then one that builds on it, then one
        // elsewhere.
        set(
            &mut workspace,
            vec![
                Edit::set_value(ct1, ElementPath::top(SERIES_DESCRIPTION), "ONE"),
                Edit::set_value(ct2, ElementPath::top(SERIES_DESCRIPTION), "ONE"),
            ],
        );
        set(
            &mut workspace,
            vec![Edit::set_value(
                ct1,
                ElementPath::top(SERIES_DESCRIPTION),
                "TWO",
            )],
        );
        set(
            &mut workspace,
            vec![Edit::set_value(
                ct2,
                ElementPath::top(PATIENTS_NAME),
                "KEPT",
            )],
        );
        let lines: Vec<String> = workspace.pending().iter().map(line).collect();

        // Another program changed the Series Description the first command
        // expects.
        let original = disk.bytes(&path("ct-001.dcm")).unwrap();
        disk.put(
            &path("ct-001.dcm"),
            changed(&original, SERIES_DESCRIPTION, "OTHER"),
        );
        let report = workspace.reload_file(ct1, &disk).unwrap();
        assert_eq!(report.dropped, lines[..2]);
        assert_eq!(workspace.pending().len(), 1);
        assert_eq!(value(&workspace, ct1, SERIES_DESCRIPTION), "OTHER");
        // The dropped command's part in the other file went with it.
        assert_eq!(
            value(&workspace, ct2, SERIES_DESCRIPTION),
            match &ct2_before.body.get(SERIES_DESCRIPTION).unwrap().value {
                Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
                _ => unreachable!(),
            }
        );
        assert_eq!(value(&workspace, ct2, PATIENTS_NAME), "KEPT");
        assert!(!workspace.pending_files().contains(&ct1));
    }

    #[test]
    fn a_file_that_does_not_read_again_changes_nothing() {
        let (disk, mut workspace) = opened();
        let ct1 = id(&workspace, "ct-001.dcm");
        set(
            &mut workspace,
            vec![Edit::set_value(
                ct1,
                ElementPath::top(SERIES_DESCRIPTION),
                "ONE",
            )],
        );
        let before = workspace.get(ct1).unwrap().file.clone();
        disk.remove(&path("ct-001.dcm"));
        let error = workspace.reload_file(ct1, &disk).unwrap_err();
        assert_eq!(
            error,
            ReloadError::Unreadable("ct-001.dcm".to_owned(), OpenSkipReason::CouldNotRead)
        );
        assert_eq!(
            error.to_string(),
            "ct-001.dcm could not be read again: Could not read file"
        );
        assert_eq!(workspace.get(ct1).unwrap().file, before);
        assert_eq!(workspace.pending().len(), 1);
        assert!(workspace.reload_saved(ct1, &disk).is_err());
        assert_eq!(workspace.get(ct1).unwrap().file, before);
        assert_eq!(
            workspace.reload_file(FileId(999), &disk),
            Err(ReloadError::NotOpen(FileId(999)))
        );
    }

    #[test]
    fn a_saved_file_is_taken_in_with_its_new_length_and_stamp() {
        let (disk, mut workspace) = opened();
        let ct1 = id(&workspace, "ct-001.dcm");
        set(
            &mut workspace,
            vec![Edit::set_value(
                ct1,
                ElementPath::top(SERIES_DESCRIPTION),
                "A MUCH LONGER STATION NAME",
            )],
        );
        // What the save writes: the model as it is, Pixel Data from disk.
        let original = disk.bytes(&path("ct-001.dcm")).unwrap();
        let mut written = Vec::new();
        workspace
            .get(ct1)
            .unwrap()
            .file
            .write(&mut written, Some(&mut Cursor::new(original.clone())))
            .unwrap();
        assert_ne!(written.len(), original.len());
        disk.put(&path("ct-001.dcm"), written.clone());

        let before = workspace.revision();
        workspace.reload_saved(ct1, &disk).unwrap();
        assert!(workspace.revision() > before);
        assert_eq!(workspace.file_revision(ct1), Some(workspace.revision()));
        let open = workspace.get(ct1).unwrap();
        assert_eq!(open.file.source_len, written.len() as u64);
        assert_eq!(open.stamp.unwrap().len, written.len() as u64);
        assert_eq!(
            value(&workspace, ct1, SERIES_DESCRIPTION),
            "A MUCH LONGER STATION NAME"
        );
        // The history is the save's to clear.
        assert_eq!(workspace.pending().len(), 1);
    }
}
