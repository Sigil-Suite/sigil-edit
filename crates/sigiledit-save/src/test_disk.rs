// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An in-memory disk for the unit tests: files with their bytes and times,
//! folders made, the journal among the files, and a failure (or a crash, a
//! panic) that can be made to happen at the nth call of any step, or the
//! nth read-back made to differ. It is both the disk files are opened from
//! and the one they are saved to.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use sigiledit_dicom::{ElementPath, ReadSeek, WriteError};
use sigiledit_model::open::{EntryKind, Source};
use sigiledit_model::{
    CommandKind, Edit, FileId, FileSource, FileStamp, Location, Source as EditSource, Workspace,
};
use test_corpus::{DEFAULT_SEED, SessionSpec};

use crate::fs::SaveFs;

/// A step of [`SaveFs`] a failure can be made to happen at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Op {
    OpenSource,
    WriteTemp,
    CreateDir,
    CopyBackup,
    Swap,
    ReadBack,
    WriteJournal,
    WriteNew,
    RemoveJournal,
}

/// The modification time of the files on the disk at the start.
pub(crate) fn opened_time() -> SystemTime {
    SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)
}

/// The journal's path in the tests.
pub(crate) fn journal_path() -> PathBuf {
    Path::new("/data").join("save-journal.json")
}

#[derive(Clone, Default, PartialEq, Eq)]
struct State {
    files: BTreeMap<PathBuf, (Vec<u8>, Option<SystemTime>)>,
    dirs: BTreeSet<PathBuf>,
}

/// The disk: see the module documentation.
#[derive(Default)]
pub(crate) struct TestDisk {
    state: Mutex<State>,
    /// The step to fail, and at which of its calls, counted from 0.
    fail: Mutex<Option<(Op, usize)>>,
    /// Whether that step panics, as a crash, rather than fails.
    crash: Mutex<bool>,
    /// The read-back to return altered bytes, counted from 0.
    corrupt: Mutex<Option<usize>>,
    calls: Mutex<BTreeMap<Op, usize>>,
}

/// The small session on a disk under `/p`, opened.
pub(crate) fn opened() -> (TestDisk, Workspace) {
    let disk = TestDisk::default();
    for file in test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL) {
        let path = Path::new("/p").join(&file.name);
        disk.put(&path, file.bytes);
        disk.touch(&path, opened_time());
    }
    let mut workspace = Workspace::new();
    workspace.open(&[PathBuf::from("/p")], &disk);
    (disk, workspace)
}

/// Sets Institution Name to *EDITED* in the files at `names`, relative
/// to the session's folder, as one command. Returns their ids.
pub(crate) fn set(workspace: &mut Workspace, names: &[&str]) -> Vec<FileId> {
    let ids: Vec<FileId> = names
        .iter()
        .map(|name| {
            workspace
                .files()
                .iter()
                .find(|open| relative(&open.location) == *name)
                .unwrap_or_else(|| panic!("{name} is open"))
                .id
        })
        .collect();
    let edits = ids
        .iter()
        .map(|&id| Edit::set_value(id, ElementPath::top(0x0008_0080), "EDITED"))
        .collect();
    workspace
        .apply(CommandKind::SetValue, edits, EditSource::User)
        .unwrap();
    ids
}

/// A location relative to the session's folder, or its zip entry's name,
/// with `/` separators.
fn relative(location: &Location) -> String {
    match location {
        Location::Disk(path) => path
            .strip_prefix("/p")
            .unwrap_or(path)
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Location::ZipEntry { entry, .. } => entry.clone(),
    }
}

impl TestDisk {
    /// The small session with its DICOMDIR, the folder opened.
    pub(crate) fn with_dicomdir() -> (TestDisk, Workspace) {
        let disk = TestDisk::default();
        let files = test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL);
        disk.put(
            &Path::new("/p").join("DICOMDIR"),
            test_corpus::dicomdir(&files, &[]).bytes,
        );
        for file in files {
            disk.put(&Path::new("/p").join(&file.name), file.bytes);
        }
        let mut workspace = Workspace::new();
        workspace.open(&[PathBuf::from("/p")], &disk);
        (disk, workspace)
    }

    /// The small session in a zip archive, opened.
    pub(crate) fn zipped() -> (TestDisk, Workspace) {
        let disk = TestDisk::default();
        let files = test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL);
        disk.put(
            &Path::new("/z").join("session.zip"),
            test_corpus::zip_of(&files),
        );
        let mut workspace = Workspace::new();
        workspace.open(&[Path::new("/z").join("session.zip")], &disk);
        (disk, workspace)
    }

    /// Makes the `nth` call of `op` from now on fail.
    pub(crate) fn fail(&self, op: Op, nth: usize) {
        *self.fail.lock().unwrap() = Some((op, nth));
        *self.crash.lock().unwrap() = false;
        self.calls.lock().unwrap().clear();
    }

    /// Makes the `nth` call of `op` from now on panic before it does
    /// anything, as when the app is killed: catch it with
    /// [`std::panic::catch_unwind`].
    pub(crate) fn crash(&self, op: Op, nth: usize) {
        self.fail(op, nth);
        *self.crash.lock().unwrap() = true;
    }

    /// Makes the `nth` read-back from now on return bytes other than those
    /// on disk.
    pub(crate) fn corrupt_read_back(&self, nth: usize) {
        *self.corrupt.lock().unwrap() = Some(nth);
        self.calls.lock().unwrap().clear();
    }

    /// No failure, crash or corruption from now on.
    pub(crate) fn heal(&self) {
        *self.fail.lock().unwrap() = None;
        *self.crash.lock().unwrap() = false;
        *self.corrupt.lock().unwrap() = None;
    }

    /// Counts a call of `op`, and returns which it was, counted from 0.
    fn count(&self, op: Op) -> usize {
        let mut calls = self.calls.lock().unwrap();
        let count = calls.entry(op).or_default();
        let now = *count;
        *count += 1;
        now
    }

    /// Counts a call of `op`, failing it when it is the one to fail.
    fn call(&self, op: Op) -> io::Result<()> {
        let now = self.count(op);
        if *self.fail.lock().unwrap() == Some((op, now)) {
            // No lock is held here, so a crash poisons none.
            if *self.crash.lock().unwrap() {
                panic!("injected crash at {op:?} {now}");
            }
            return Err(io::Error::other("injected failure"));
        }
        Ok(())
    }

    /// A copy of the files and folders, without failures.
    pub(crate) fn snapshot(&self) -> TestDisk {
        TestDisk {
            state: Mutex::new(self.state.lock().unwrap().clone()),
            ..TestDisk::default()
        }
    }

    /// Whether the files and folders are those of `other`.
    pub(crate) fn same_as(&self, other: &TestDisk) -> bool {
        *self.state.lock().unwrap() == *other.state.lock().unwrap()
    }

    /// Every file's path.
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.state.lock().unwrap().files.keys().cloned().collect()
    }

    /// The bytes of the file at `path`.
    pub(crate) fn get(&self, path: &Path) -> Option<Vec<u8>> {
        self.state
            .lock()
            .unwrap()
            .files
            .get(path)
            .map(|(bytes, _)| bytes.clone())
    }

    /// Writes the file at `path`, keeping its time.
    pub(crate) fn put(&self, path: &Path, bytes: Vec<u8>) {
        let mut state = self.state.lock().unwrap();
        let time = state.files.get(path).and_then(|(_, time)| *time);
        state.files.insert(path.to_path_buf(), (bytes, time));
    }

    /// Sets the modification time of the file at `path`.
    pub(crate) fn touch(&self, path: &Path, time: SystemTime) {
        if let Some((_, modified)) = self.state.lock().unwrap().files.get_mut(path) {
            *modified = Some(time);
        }
    }

    /// Removes the file at `path`.
    pub(crate) fn remove(&self, path: &Path) {
        self.state.lock().unwrap().files.remove(path);
    }

    fn bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.get(path).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn file_stamp(&self, path: &Path) -> io::Result<FileStamp> {
        let state = self.state.lock().unwrap();
        let (bytes, modified) = state.files.get(path).ok_or(io::ErrorKind::NotFound)?;
        Ok(FileStamp {
            len: bytes.len() as u64,
            modified: *modified,
        })
    }

    fn is_folder(&self, path: &Path) -> bool {
        let state = self.state.lock().unwrap();
        state.dirs.contains(path)
            || state
                .files
                .keys()
                .any(|file| file != path && file.starts_with(path))
    }

    fn names(&self, dir: &Path) -> Vec<PathBuf> {
        let state = self.state.lock().unwrap();
        let mut names: BTreeSet<PathBuf> = BTreeSet::new();
        for path in state.files.keys().chain(&state.dirs) {
            if let Ok(rest) = path.strip_prefix(dir)
                && let Some(first) = rest.components().next()
            {
                names.insert(dir.join(first));
            }
        }
        names.into_iter().collect()
    }
}

impl FileSource for TestDisk {
    fn kind(&self, path: &Path) -> io::Result<EntryKind> {
        if self.state.lock().unwrap().files.contains_key(path) {
            Ok(EntryKind::File)
        } else if self.is_folder(path) {
            Ok(EntryKind::Folder)
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(self.names(dir))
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
        self.file_stamp(path)
    }
}

impl SaveFs for TestDisk {
    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        self.file_stamp(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        Ok(self
            .names(dir)
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect())
    }

    fn exists(&self, path: &Path) -> bool {
        self.state.lock().unwrap().files.contains_key(path) || self.is_folder(path)
    }

    fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        self.call(Op::OpenSource)?;
        Ok(Box::new(Cursor::new(self.bytes(path)?)))
    }

    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        if self.exists(temp) {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
        }
        let mut out = Vec::new();
        write(&mut out)?;
        if let Err(error) = self.call(Op::WriteTemp) {
            // Part written, as when a disk fills up.
            out.truncate(out.len() / 2);
            self.put(temp, out);
            return Err(error.into());
        }
        self.put(temp, out);
        Ok(())
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        self.call(Op::CreateDir)?;
        let mut at = Some(dir);
        while let Some(folder) = at {
            if folder.as_os_str().is_empty() || self.exists(folder) {
                break;
            }
            self.state.lock().unwrap().dirs.insert(folder.to_path_buf());
            at = folder.parent();
        }
        Ok(())
    }

    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.call(Op::CopyBackup)?;
        if self.exists(to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        // A copy keeps the original's time, as the real disk's does.
        let state = &mut self.state.lock().unwrap();
        let copy = state
            .files
            .get(from)
            .cloned()
            .ok_or(io::ErrorKind::NotFound)?;
        state.files.insert(to.to_path_buf(), copy);
        Ok(())
    }

    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
        self.call(Op::Swap)?;
        let mut state = self.state.lock().unwrap();
        let (bytes, kept) = state.files.remove(temp).ok_or(io::ErrorKind::NotFound)?;
        // A new file: a time of its own, unless it is a copy that kept one.
        let time =
            kept.unwrap_or(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000_000));
        state
            .files
            .insert(target.to_path_buf(), (bytes, Some(time)));
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.state
            .lock()
            .unwrap()
            .files
            .remove(path)
            .map(|_| ())
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        if !self.names(dir).is_empty() {
            return Err(io::Error::other("not empty"));
        }
        self.state.lock().unwrap().dirs.remove(dir);
        Ok(())
    }

    fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        self.call(Op::ReadBack)?;
        let mut bytes = self.bytes(path)?;
        let nth = self.calls.lock().unwrap()[&Op::ReadBack] - 1;
        let at = 200.min(bytes.len().saturating_sub(1));
        if *self.corrupt.lock().unwrap() == Some(nth)
            && let Some(byte) = bytes.get_mut(at)
        {
            *byte ^= 0xff;
        }
        Ok(Box::new(Cursor::new(bytes)))
    }

    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.call(Op::WriteJournal)?;
        self.put(path, bytes.to_vec());
        Ok(())
    }

    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        // Counted as the journal's write, which is the same step.
        self.write_journal(path, bytes)
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.call(Op::WriteNew)?;
        if self.exists(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.put(path, bytes.to_vec());
        Ok(())
    }

    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        Ok(self.get(path))
    }

    fn remove_journal(&self, path: &Path) -> io::Result<()> {
        self.call(Op::RemoveJournal)?;
        self.remove(path);
        Ok(())
    }
}
