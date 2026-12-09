// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The web build's files (requirement 1.3): the folders and files the user
//! picks, held in memory as a [`WebVolume`] behind the same seams the
//! desktop's disk is behind, [`FileSource`] for opening and [`SaveFs`] for
//! saving. There is one save path: the save engine runs on the volume
//! exactly as it runs on the disk, step by step and synchronously, and its
//! all-or-nothing rules (9.6) and its rule that a failed write of copies
//! leaves the output folder as it was hold on the volume as they do there.
//!
//! The browser's File System Access API is asynchronous, so the volume
//! meets it only at two points, both outside the engine:
//!
//! - **Picking.** Each folder or file the user picks is read whole into the
//!   volume under a root of its own, `/‹name›`, before anything opens it.
//!   The contents of a backup folder ([`BACKUP_FOLDER`]) are listed, so new
//!   backups never take a name already there, but not read. A folder
//!   picked again, or one inside it, is read again in place
//!   ([`WebVolume::reload`]), so the volume never shows older contents
//!   than the disk has.
//! - **Flushing.** Once a save has succeeded on the volume, [`flush`]
//!   writes its net effect to the user's folders: the [`Step`]s
//!   [`WebVolume::changes`] lists, new folders, then new files, then
//!   replaced files, then removals. Temporary files the save made and
//!   removed again never reach the disk. When a step fails, the steps
//!   already applied are undone, newest first, from the bytes the volume
//!   still holds, so the folders are as they were; [`WebVolume::rollback`]
//!   then puts the volume back too. Once it succeeds,
//!   [`WebVolume::commit`] makes the volume's contents the new state on
//!   disk.
//!
//! The journal and the private files a save writes ([`SaveFs::write_journal`],
//! [`SaveFs::write_private`]) stay in a private area of the volume that is
//! never flushed: the web build keeps no recovery file and no journal.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use sigiledit_dicom::{ReadSeek, WriteError};
use sigiledit_model::open::{BACKUP_FOLDER, EntryKind, Source};
use sigiledit_model::{FileSource, FileStamp};
use sigiledit_save::{SaveFs, unique_name};

/// What is read into the volume at a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
    /// A folder.
    Folder,
    /// A file, read whole, with its modification time where the browser
    /// gives one.
    File {
        /// The file's bytes.
        bytes: Vec<u8>,
        /// When it was last modified.
        modified: Option<SystemTime>,
    },
    /// A file listed but not read, such as a backup: it takes its name,
    /// but cannot be opened.
    Unread {
        /// Its length in bytes.
        len: u64,
        /// When it was last modified.
        modified: Option<SystemTime>,
    },
}

/// A file in the volume.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    /// Its bytes; `None` for a file listed but not read.
    bytes: Option<Arc<[u8]>>,
    len: u64,
    modified: Option<SystemTime>,
}

impl Entry {
    fn new(bytes: Vec<u8>, modified: Option<SystemTime>) -> Self {
        Entry {
            len: bytes.len() as u64,
            bytes: Some(bytes.into()),
            modified,
        }
    }

    fn stamp(&self) -> FileStamp {
        FileStamp {
            len: self.len,
            modified: self.modified,
        }
    }

    fn bytes(&self, path: &Path) -> io::Result<Arc<[u8]>> {
        self.bytes.clone().ok_or_else(|| {
            io::Error::other(format!("{} was not read into the browser", path.display()))
        })
    }
}

/// The files and folders at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Tree {
    files: BTreeMap<PathBuf, Entry>,
    /// Every folder, roots included; never the top, `/`, which always
    /// exists.
    dirs: BTreeSet<PathBuf>,
}

impl Tree {
    fn is_dir(&self, path: &Path) -> bool {
        is_top(path) || self.dirs.contains(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.is_dir(path) || self.files.contains_key(path)
    }

    /// The names directly in `dir`, sorted.
    fn names(&self, dir: &Path) -> Vec<String> {
        let child = |path: &PathBuf| {
            (path.parent() == Some(dir))
                .then(|| path.file_name())
                .flatten()
                .map(|name| name.to_string_lossy().into_owned())
        };
        let mut names: Vec<String> = self
            .dirs
            .iter()
            .filter_map(child)
            .chain(self.files.keys().filter_map(child))
            .collect();
        names.sort();
        names
    }

    fn file(&self, path: &Path) -> io::Result<&Entry> {
        self.files.get(path).ok_or_else(|| not_found(path))
    }

    /// Fails unless the folder `path` is in is there.
    fn parent_is_dir(&self, path: &Path) -> io::Result<()> {
        match path.parent() {
            Some(parent) if self.is_dir(parent) => Ok(()),
            _ => Err(not_found(path)),
        }
    }

    /// Fails when anything is at `path`.
    fn free(&self, path: &Path) -> io::Result<()> {
        if self.exists(path) {
            Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists", path.display()),
            ))
        } else {
            Ok(())
        }
    }
}

/// Whether `path` is the top of the volume, above every root.
fn is_top(path: &Path) -> bool {
    path.parent().is_none()
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{} is not there", path.display()),
    )
}

#[derive(Debug, Default)]
struct State {
    /// What the save engine and the workspace see.
    tree: Tree,
    /// What is in the user's folders, as far as the volume knows: as read,
    /// and as flushed since.
    disk: Tree,
    /// The journal and the private files: never flushed.
    private: BTreeMap<PathBuf, Vec<u8>>,
}

/// The files the user picked, in memory: see the module documentation.
#[derive(Debug, Default)]
pub struct WebVolume {
    state: Mutex<State>,
}

/// One change [`flush`] makes to the user's folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Creates the folder.
    CreateFolder(PathBuf),
    /// Writes the file whole: a new file when `previous` is `None`.
    Write {
        /// The file.
        path: PathBuf,
        /// What it holds after the save.
        bytes: Arc<[u8]>,
        /// What it held before, to undo the write; `None` for a new file.
        previous: Option<Arc<[u8]>>,
        /// Its stamp as last read or flushed; `None` for a new file.
        before: Option<FileStamp>,
    },
    /// Removes the file.
    RemoveFile {
        /// The file.
        path: PathBuf,
        /// What it held, to undo the removal; `None` when it was not read.
        previous: Option<Arc<[u8]>>,
        /// Its stamp as last read or flushed.
        before: FileStamp,
    },
    /// Removes the empty folder.
    RemoveFolder(PathBuf),
}

impl Step {
    /// The file or folder the step changes.
    pub fn path(&self) -> &Path {
        match self {
            Step::CreateFolder(path) | Step::RemoveFolder(path) => path,
            Step::Write { path, .. } | Step::RemoveFile { path, .. } => path,
        }
    }
}

impl WebVolume {
    /// An empty volume.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while the lock was held leaves nothing half done that
        // matters more than going on: every change is one map operation.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new root for something the user picked named `name`: `/‹name›`,
    /// or `/‹name› (2)` and so on when a root of that name, ignoring case,
    /// is already there. The root is created as an empty folder.
    pub fn new_root(&self, name: &str) -> PathBuf {
        let mut state = self.lock();
        let top = Path::new("/");
        let taken = state.tree.names(top);
        let name = unique_name(taken.iter().map(String::as_str), name);
        let root = top.join(name);
        state.tree.dirs.insert(root.clone());
        state.disk.dirs.insert(root.clone());
        root
    }

    /// Records `item` at `path`, as it is in the user's folders. Each
    /// folder `path` is in must have been loaded before.
    pub fn load(&self, path: &Path, item: Loaded) {
        let mut state = self.lock();
        let State { tree, disk, .. } = &mut *state;
        for tree in [tree, disk] {
            match &item {
                Loaded::Folder => {
                    tree.dirs.insert(path.to_path_buf());
                }
                Loaded::File { bytes, modified } => {
                    tree.files
                        .insert(path.to_path_buf(), Entry::new(bytes.clone(), *modified));
                }
                Loaded::Unread { len, modified } => {
                    tree.files.insert(
                        path.to_path_buf(),
                        Entry {
                            bytes: None,
                            len: *len,
                            modified: *modified,
                        },
                    );
                }
            }
        }
    }

    /// Records `items` as what is now under the folder `at`, read again
    /// from the user's folders: what was under it before and is not in
    /// `items` is gone. A path whose contents a save has changed and not
    /// yet flushed or rolled back is left as it is.
    pub fn reload(&self, at: &Path, items: Vec<(PathBuf, Loaded)>) {
        {
            let mut state = self.lock();
            let State { tree, disk, .. } = &mut *state;
            let under = |path: &PathBuf| path != at && path.starts_with(at);
            let files: Vec<PathBuf> = disk
                .files
                .keys()
                .chain(tree.files.keys())
                .filter(|path| under(path))
                .filter(|path| tree.files.get(*path) == disk.files.get(*path))
                .cloned()
                .collect();
            for path in files {
                tree.files.remove(&path);
                disk.files.remove(&path);
            }
            let dirs: Vec<PathBuf> = disk
                .dirs
                .iter()
                .filter(|path| under(path) && tree.dirs.contains(*path))
                .cloned()
                .collect();
            for path in dirs {
                tree.dirs.remove(&path);
                disk.dirs.remove(&path);
            }
        }
        for (path, item) in items {
            let held = {
                let state = self.lock();
                state.tree.files.get(&path) != state.disk.files.get(&path)
                    || state.tree.dirs.contains(&path) != state.disk.dirs.contains(&path)
            };
            if !held {
                self.load(&path, item);
            }
        }
    }

    /// Whether the contents of the folder named `name` are listed but not
    /// read when a folder is loaded: a backup folder's.
    pub fn listed_only(name: &str) -> bool {
        name.eq_ignore_ascii_case(BACKUP_FOLDER)
    }

    /// What a flush must do so the user's folders hold what the volume
    /// does: new folders (each above those inside it), new files, replaced
    /// files, removed files, then removed folders (each inside one before
    /// the folder it is in).
    pub fn changes(&self) -> Vec<Step> {
        let state = self.lock();
        let (tree, disk) = (&state.tree, &state.disk);
        let mut created = Vec::new();
        let mut replaced = Vec::new();
        for (path, entry) in &tree.files {
            let Some(bytes) = entry.bytes.clone() else {
                continue;
            };
            match disk.files.get(path) {
                None => created.push(Step::Write {
                    path: path.clone(),
                    bytes,
                    previous: None,
                    before: None,
                }),
                Some(old) if old.bytes.as_ref() != Some(&bytes) => replaced.push(Step::Write {
                    path: path.clone(),
                    bytes,
                    previous: old.bytes.clone(),
                    before: Some(old.stamp()),
                }),
                Some(_) => {}
            }
        }
        let removed = disk
            .files
            .iter()
            .filter(|(path, _)| !tree.files.contains_key(*path))
            .map(|(path, old)| Step::RemoveFile {
                path: path.clone(),
                previous: old.bytes.clone(),
                before: old.stamp(),
            });
        let new_folders = tree
            .dirs
            .difference(&disk.dirs)
            .map(|dir| Step::CreateFolder(dir.clone()));
        let mut gone: Vec<&PathBuf> = disk.dirs.difference(&tree.dirs).collect();
        gone.reverse();
        let gone_folders = gone.into_iter().map(|dir| Step::RemoveFolder(dir.clone()));
        new_folders
            .chain(created)
            .chain(replaced)
            .chain(removed)
            .chain(gone_folders)
            .collect()
    }

    /// After a flush that succeeded: what the volume holds is what is on
    /// disk, with the stamps the browser gave the files it wrote.
    pub fn commit(&self, written: &[(PathBuf, FileStamp)]) {
        let mut state = self.lock();
        for (path, stamp) in written {
            if let Some(entry) = state.tree.files.get_mut(path) {
                entry.len = stamp.len;
                entry.modified = stamp.modified;
            }
        }
        state.disk = state.tree.clone();
    }

    /// After a flush that failed: the files it put back have the stamps
    /// the browser gave them then, so the next save does not take them
    /// for files changed outside the app. Call before [`Self::rollback`].
    pub fn restamp(&self, put_back: &[(PathBuf, FileStamp)]) {
        let mut state = self.lock();
        for (path, stamp) in put_back {
            if let Some(entry) = state.disk.files.get_mut(path) {
                entry.len = stamp.len;
                entry.modified = stamp.modified;
            }
        }
    }

    /// After a flush that failed, or a save that is given up: the volume
    /// holds again what is on disk.
    pub fn rollback(&self) {
        let mut state = self.lock();
        state.tree = state.disk.clone();
    }
}

impl FileSource for WebVolume {
    fn kind(&self, path: &Path) -> io::Result<EntryKind> {
        let state = self.lock();
        if state.tree.is_dir(path) {
            Ok(EntryKind::Folder)
        } else {
            state.tree.file(path).map(|_| EntryKind::File)
        }
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let state = self.lock();
        if !state.tree.is_dir(dir) {
            return Err(not_found(dir));
        }
        Ok(state
            .tree
            .names(dir)
            .into_iter()
            .map(|name| dir.join(name))
            .collect())
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let state = self.lock();
        Ok(state.tree.file(path)?.bytes(path)?.to_vec())
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Source>> {
        let state = self.lock();
        Ok(Box::new(Cursor::new(state.tree.file(path)?.bytes(path)?)))
    }

    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        if self.lock().tree.exists(path) {
            Ok(path.to_path_buf())
        } else {
            Err(not_found(path))
        }
    }

    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        Ok(self.lock().tree.file(path)?.stamp())
    }
}

impl SaveFs for WebVolume {
    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        FileSource::stamp(self, path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        Ok(self.lock().tree.names(dir))
    }

    fn exists(&self, path: &Path) -> bool {
        self.lock().tree.exists(path)
    }

    fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        let state = self.lock();
        Ok(Box::new(Cursor::new(state.tree.file(path)?.bytes(path)?)))
    }

    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        {
            let state = self.lock();
            state.tree.free(temp)?;
            state.tree.parent_is_dir(temp)?;
        }
        // Written outside the lock: `write` may read the source files.
        let mut bytes = Vec::new();
        let written = write(&mut bytes);
        // As on disk, what was written stays until the save removes it.
        self.lock()
            .tree
            .files
            .insert(temp.to_path_buf(), Entry::new(bytes, None));
        written
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        let mut state = self.lock();
        let mut missing = Vec::new();
        for folder in dir.ancestors() {
            if state.tree.is_dir(folder) {
                break;
            }
            if state.tree.files.contains_key(folder) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} is a file", folder.display()),
                ));
            }
            missing.push(folder.to_path_buf());
        }
        state.tree.dirs.extend(missing);
        Ok(())
    }

    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut state = self.lock();
        let entry = state.tree.file(from)?.clone();
        entry.bytes(from)?;
        state.tree.free(to)?;
        state.tree.parent_is_dir(to)?;
        state.tree.files.insert(to.to_path_buf(), entry);
        Ok(())
    }

    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
        let mut state = self.lock();
        if state.tree.is_dir(target) {
            return Err(io::Error::other(format!(
                "{} is a folder",
                target.display()
            )));
        }
        state.tree.parent_is_dir(target)?;
        let entry = state
            .tree
            .files
            .remove(temp)
            .ok_or_else(|| not_found(temp))?;
        state.tree.files.insert(target.to_path_buf(), entry);
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.lock()
            .tree
            .files
            .remove(path)
            .map(drop)
            .ok_or_else(|| not_found(path))
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        let mut state = self.lock();
        if is_top(dir) || !state.tree.dirs.contains(dir) {
            return Err(not_found(dir));
        }
        if !state.tree.names(dir).is_empty() {
            return Err(io::Error::other(format!("{} is not empty", dir.display())));
        }
        state.tree.dirs.remove(dir);
        Ok(())
    }

    fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        let state = self.lock();
        Ok(Box::new(Cursor::new(state.tree.file(path)?.bytes(path)?)))
    }

    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_private(path, bytes)
    }

    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.lock()
            .private
            .insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut state = self.lock();
        state.tree.free(path)?;
        state.tree.parent_is_dir(path)?;
        state
            .tree
            .files
            .insert(path.to_path_buf(), Entry::new(bytes.to_vec(), None));
        Ok(())
    }

    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        Ok(self.lock().private.get(path).cloned())
    }

    fn remove_journal(&self, path: &Path) -> io::Result<()> {
        self.lock().private.remove(path);
        Ok(())
    }
}

/// Where [`flush`] applies its steps: the user's folders, through the
/// browser. Each call is one change, and fails as the browser refuses it,
/// with [`io::ErrorKind::PermissionDenied`] when permission is denied and
/// [`io::ErrorKind::NotFound`] when a folder or file is gone.
// The futures are awaited where they are made, on the one thread the web
// build has, so they need no `Send` bound.
#[allow(async_fn_in_trait)]
pub trait FlushSink {
    /// Creates the folder `path`, whose folder is there.
    async fn create_folder(&self, path: &Path) -> io::Result<()>;
    /// Creates the file `path`, which must not be there, as `bytes`. When
    /// it cannot be written whole, it is not left behind. Returns its stamp
    /// once written, where the browser gives it.
    async fn create_file(&self, path: &Path, bytes: &[u8]) -> io::Result<Option<FileStamp>>;
    /// Replaces the file `path` whole with `bytes`, in one step. When
    /// `before` is given, the file must still have that stamp, so a file
    /// changed on disk since it was read is never overwritten. Returns the
    /// file's stamp once written, where the browser gives it.
    async fn write(
        &self,
        path: &Path,
        bytes: &[u8],
        before: Option<FileStamp>,
    ) -> io::Result<Option<FileStamp>>;
    /// Removes the file `path`; when `before` is given, only if it still
    /// has that stamp.
    async fn remove_file(&self, path: &Path, before: Option<FileStamp>) -> io::Result<()>;
    /// Removes the empty folder `path`.
    async fn remove_folder(&self, path: &Path) -> io::Result<()>;
}

/// Why a flush failed.
#[derive(Debug)]
pub struct FlushError {
    /// The file or folder it failed at.
    pub path: PathBuf,
    /// Why.
    pub error: io::Error,
    /// The steps already applied that could not be undone, each with why:
    /// empty when the folders are as they were.
    pub not_undone: Vec<(PathBuf, io::Error)>,
    /// The files put back by rewriting or recreating them, with the stamps
    /// the browser gave them, for [`WebVolume::restamp`].
    pub put_back: Vec<(PathBuf, FileStamp)>,
}

/// *Couldn't write ‹name›: ‹reason›, while writing it to your folder. No
/// file was changed, and your edits are still pending.* When steps could
/// not be undone, it names them instead.
impl fmt::Display for FlushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Couldn't write {}: {}, while writing it to your folder",
            name_of(&self.path),
            self.error
        )?;
        if self.not_undone.is_empty() {
            return f.write_str(". No file was changed, and your edits are still pending.");
        }
        let names: Vec<String> = self
            .not_undone
            .iter()
            .map(|(path, error)| format!("{} ({error})", name_of(path)))
            .collect();
        write!(
            f,
            ". These could not be put back as they were: {}. Your edits are still pending.",
            names.join(", ")
        )
    }
}

impl std::error::Error for FlushError {}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Applies `steps` through `sink`, in order. Returns the stamps of the
/// files written, for [`WebVolume::commit`]. When a step fails, the steps
/// already applied are undone, newest first, so the folders are as they
/// were; what could not be undone is in the error.
pub async fn flush(
    steps: &[Step],
    sink: &impl FlushSink,
) -> Result<Vec<(PathBuf, FileStamp)>, FlushError> {
    let mut written = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let result = match step {
            Step::CreateFolder(path) => sink.create_folder(path).await,
            Step::Write {
                path,
                bytes,
                previous,
                before,
            } => match if previous.is_some() {
                sink.write(path, bytes, *before).await
            } else {
                sink.create_file(path, bytes).await
            } {
                Ok(stamp) => {
                    if let Some(stamp) = stamp {
                        written.push((path.clone(), stamp));
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Step::RemoveFile { path, before, .. } => sink.remove_file(path, Some(*before)).await,
            Step::RemoveFolder(path) => sink.remove_folder(path).await,
        };
        if let Err(error) = result {
            let (not_undone, put_back) = undo(&steps[..index], sink).await;
            return Err(FlushError {
                path: step.path().to_path_buf(),
                error,
                not_undone,
                put_back,
            });
        }
    }
    Ok(written)
}

/// What could not be undone, and the stamps of the files put back.
type Undone = (Vec<(PathBuf, io::Error)>, Vec<(PathBuf, FileStamp)>);

/// Undoes `applied`, newest first. Returns what could not be undone, and
/// the stamps of the files it rewrote or recreated.
async fn undo(applied: &[Step], sink: &impl FlushSink) -> Undone {
    let mut failed = Vec::new();
    let mut put_back = Vec::new();
    for step in applied.iter().rev() {
        let result = match step {
            Step::CreateFolder(path) => sink.remove_folder(path).await,
            Step::Write {
                path,
                previous: None,
                ..
            } => sink.remove_file(path, None).await,
            Step::Write {
                path,
                previous: Some(previous),
                ..
            } => sink
                .write(path, previous, None)
                .await
                .map(|stamp| put_back.extend(stamp.map(|stamp| (path.clone(), stamp)))),
            Step::RemoveFile {
                path,
                previous: Some(previous),
                ..
            } => sink
                .create_file(path, previous)
                .await
                .map(|stamp| put_back.extend(stamp.map(|stamp| (path.clone(), stamp)))),
            Step::RemoveFile {
                path,
                previous: None,
                ..
            } => Err(io::Error::other(format!(
                "{} was not read, so it cannot be put back",
                path.display()
            ))),
            Step::RemoveFolder(path) => sink.create_folder(path).await,
        };
        if let Err(error) = result {
            failed.push((step.path().to_path_buf(), error));
        }
    }
    (failed, put_back)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};
    use std::time::Duration;

    use super::*;

    /// Runs `future`, which never waits: the fake sink's are ready at once.
    fn ready<T>(future: impl Future<Output = T>) -> T {
        let mut context = Context::from_waker(Waker::noop());
        match pin!(future).poll(&mut context) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("the fake sink never waits"),
        }
    }

    /// The top of the volume.
    fn top() -> PathBuf {
        PathBuf::from("/")
    }

    /// A volume with the folder `CT` picked: `a.dcm`, `b.dcm` and
    /// `sub/c.dcm`, and one backup listed in `.sigiledit-backups/old`.
    fn picked() -> (WebVolume, PathBuf) {
        let volume = WebVolume::new();
        let root = volume.new_root("CT");
        let file = |bytes: &[u8]| Loaded::File {
            bytes: bytes.to_vec(),
            modified: None,
        };
        volume.load(&root.join("a.dcm"), file(b"a"));
        volume.load(&root.join("b.dcm"), file(b"b"));
        volume.load(&root.join("sub"), Loaded::Folder);
        volume.load(&root.join("sub").join("c.dcm"), file(b"c"));
        let backups = root.join(BACKUP_FOLDER);
        volume.load(&backups, Loaded::Folder);
        volume.load(&backups.join("old"), Loaded::Folder);
        volume.load(
            &backups.join("old").join("a.dcm"),
            Loaded::Unread {
                len: 1,
                modified: None,
            },
        );
        (volume, root)
    }

    #[test]
    fn a_picked_folder_gets_a_root_of_its_own() {
        let volume = WebVolume::new();
        assert_eq!(volume.new_root("CT"), top().join("CT"));
        assert_eq!(volume.new_root("ct"), top().join("ct (2)"));
        assert_eq!(volume.new_root("MR"), top().join("MR"));
        assert_eq!(
            SaveFs::list(&volume, &top()).unwrap(),
            ["CT", "MR", "ct (2)"]
        );
    }

    #[test]
    fn files_open_from_the_volume() {
        let (volume, root) = picked();
        assert_eq!(volume.kind(&root).unwrap(), EntryKind::Folder);
        assert_eq!(volume.kind(&root.join("a.dcm")).unwrap(), EntryKind::File);
        assert_eq!(
            volume.kind(&root.join("none")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            FileSource::list(&volume, &root).unwrap(),
            [
                root.join(BACKUP_FOLDER),
                root.join("a.dcm"),
                root.join("b.dcm"),
                root.join("sub")
            ]
        );
        assert_eq!(volume.read(&root.join("sub").join("c.dcm")).unwrap(), b"c");
        let mut read = Vec::new();
        volume
            .open(&root.join("b.dcm"))
            .unwrap()
            .read_to_end(&mut read)
            .unwrap();
        assert_eq!(read, b"b");
        assert_eq!(volume.canonical(&root).unwrap(), root);
        assert!(volume.canonical(&root.join("none")).is_err());
        assert_eq!(
            FileSource::stamp(&volume, &root.join("a.dcm")).unwrap().len,
            1
        );
    }

    #[test]
    fn a_backup_listed_but_not_read_takes_its_name_and_does_not_open() {
        let (volume, root) = picked();
        let backup = root.join(BACKUP_FOLDER).join("old").join("a.dcm");
        assert!(SaveFs::exists(&volume, &backup));
        assert!(volume.read(&backup).is_err());
        assert!(volume.changes().is_empty(), "nothing to flush");
        assert!(WebVolume::listed_only(".SigilEdit-Backups"));
        assert!(!WebVolume::listed_only("sub"));
    }

    #[test]
    fn the_save_steps_change_the_volume_as_they_change_a_disk() {
        let (volume, root) = picked();
        let target = root.join("a.dcm");
        let temp = root.join(".a.dcm.sigiledit-tmp");
        volume
            .write_temp(&temp, &mut |out| Ok(out.write_all(b"new")?))
            .unwrap();
        assert!(
            volume
                .write_temp(&temp, &mut |out| Ok(out.write_all(b"again")?))
                .is_err(),
            "a temporary file never overwrites"
        );
        assert!(
            volume
                .write_temp(&root.join("none").join("x"), &mut |_| Ok(()))
                .is_err(),
            "its folder must be there"
        );
        let backup = root.join("backups").join("day").join("a.dcm");
        volume.create_dir_all(backup.parent().unwrap()).unwrap();
        volume.copy_backup(&target, &backup).unwrap();
        assert!(volume.copy_backup(&target, &backup).is_err());
        volume.swap(&temp, &target).unwrap();
        assert!(!SaveFs::exists(&volume, &temp));
        let mut read = Vec::new();
        volume
            .read_back(&target)
            .unwrap()
            .read_to_end(&mut read)
            .unwrap();
        assert_eq!(read, b"new");
        assert_eq!(volume.read(&backup).unwrap(), b"a");
        assert!(
            volume.remove_dir(&root.join("backups")).is_err(),
            "not empty"
        );
        volume.remove_file(&backup).unwrap();
        volume.remove_dir(backup.parent().unwrap()).unwrap();
        volume.remove_dir(&root.join("backups")).unwrap();
        assert!(volume.remove_file(&backup).is_err());
        volume.write_new(&root.join("log.csv"), b"log").unwrap();
        assert_eq!(
            volume
                .write_new(&root.join("log.csv"), b"again")
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    // The web build keeps no journal: it is never among what is flushed.
    #[test]
    fn the_journal_and_private_files_are_never_flushed() {
        let (volume, root) = picked();
        let journal = top().join("data").join("save-journal.json");
        assert_eq!(volume.read_journal(&journal).unwrap(), None);
        volume.write_journal(&journal, b"{}").unwrap();
        volume
            .write_private(&root.join("changelog.json"), b"{}")
            .unwrap();
        assert_eq!(
            volume.read_journal(&journal).unwrap().as_deref(),
            Some(&b"{}"[..])
        );
        assert!(volume.changes().is_empty());
        assert!(!SaveFs::exists(&volume, &journal));
        volume.remove_journal(&journal).unwrap();
        assert_eq!(volume.read_journal(&journal).unwrap(), None);
    }

    #[test]
    fn the_changes_are_the_net_effect_in_order() {
        let (volume, root) = picked();
        // A temporary file made and removed again is not among them.
        let temp = root.join(".x.sigiledit-tmp");
        volume.write_temp(&temp, &mut |_| Ok(())).unwrap();
        volume.remove_file(&temp).unwrap();
        // A replaced file, a new folder with a new file, and a removal.
        let new_temp = root.join(".a.dcm.sigiledit-tmp");
        volume
            .write_temp(&new_temp, &mut |out| Ok(out.write_all(b"A")?))
            .unwrap();
        volume.swap(&new_temp, &root.join("a.dcm")).unwrap();
        let out = root.join("out").join("deep");
        volume.create_dir_all(&out).unwrap();
        volume.write_new(&out.join("n.dcm"), b"n").unwrap();
        volume.remove_file(&root.join("sub").join("c.dcm")).unwrap();
        volume.remove_dir(&root.join("sub")).unwrap();

        let paths: Vec<(&str, PathBuf)> = volume
            .changes()
            .iter()
            .map(|step| {
                let kind = match step {
                    Step::CreateFolder(_) => "create folder",
                    Step::Write { previous: None, .. } => "new file",
                    Step::Write { .. } => "replace",
                    Step::RemoveFile { .. } => "remove file",
                    Step::RemoveFolder(_) => "remove folder",
                };
                (kind, step.path().to_path_buf())
            })
            .collect();
        assert_eq!(
            paths,
            [
                ("create folder", root.join("out")),
                ("create folder", out.clone()),
                ("new file", out.join("n.dcm")),
                ("replace", root.join("a.dcm")),
                ("remove file", root.join("sub").join("c.dcm")),
                ("remove folder", root.join("sub")),
            ]
        );
    }

    /// One call the fake sink received.
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Call {
        CreateFolder(PathBuf),
        Create(PathBuf, Vec<u8>),
        Write(PathBuf, Vec<u8>),
        RemoveFile(PathBuf),
        RemoveFolder(PathBuf),
    }

    /// The user's folders as a list of calls, failing the `fail`th call
    /// (counted from 0), and every call after it when `broken`. Each file
    /// written gets a stamp of its own, and a write or removal with a
    /// `before` that is not the file's stamp fails, as in the browser.
    #[derive(Default)]
    struct FakeSink {
        calls: RefCell<Vec<Call>>,
        fail: Option<usize>,
        broken: bool,
        stamps: RefCell<BTreeMap<PathBuf, FileStamp>>,
    }

    impl FakeSink {
        /// Records `call`; returns the stamp the file it writes gets.
        fn record(&self, call: Call) -> io::Result<FileStamp> {
            let mut calls = self.calls.borrow_mut();
            let index = calls.len();
            calls.push(call);
            match self.fail {
                Some(fail) if index == fail || (self.broken && index > fail) => Err(
                    io::Error::new(io::ErrorKind::PermissionDenied, "permission denied"),
                ),
                _ => Ok(FileStamp {
                    len: 0,
                    modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(index as u64)),
                }),
            }
        }

        /// Fails when the file's stamp is known and is not `before`.
        fn check(&self, path: &Path, before: Option<FileStamp>) -> io::Result<()> {
            match (before, self.stamps.borrow().get(path)) {
                (Some(before), Some(now)) if before != *now => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "has changed since it was opened",
                )),
                _ => Ok(()),
            }
        }

        /// Records that `path` now holds `bytes`, with `stamp`.
        fn wrote(&self, path: &Path, bytes: &[u8], stamp: FileStamp) -> Option<FileStamp> {
            let stamp = FileStamp {
                len: bytes.len() as u64,
                ..stamp
            };
            self.stamps.borrow_mut().insert(path.to_path_buf(), stamp);
            Some(stamp)
        }
    }

    impl FlushSink for FakeSink {
        async fn create_folder(&self, path: &Path) -> io::Result<()> {
            self.record(Call::CreateFolder(path.to_path_buf()))
                .map(drop)
        }

        async fn create_file(&self, path: &Path, bytes: &[u8]) -> io::Result<Option<FileStamp>> {
            let stamp = self.record(Call::Create(path.to_path_buf(), bytes.to_vec()))?;
            Ok(self.wrote(path, bytes, stamp))
        }

        async fn write(
            &self,
            path: &Path,
            bytes: &[u8],
            before: Option<FileStamp>,
        ) -> io::Result<Option<FileStamp>> {
            let stamp = self.record(Call::Write(path.to_path_buf(), bytes.to_vec()))?;
            self.check(path, before)?;
            Ok(self.wrote(path, bytes, stamp))
        }

        async fn remove_file(&self, path: &Path, before: Option<FileStamp>) -> io::Result<()> {
            self.record(Call::RemoveFile(path.to_path_buf()))?;
            self.check(path, before)?;
            self.stamps.borrow_mut().remove(path);
            Ok(())
        }

        async fn remove_folder(&self, path: &Path) -> io::Result<()> {
            self.record(Call::RemoveFolder(path.to_path_buf()))
                .map(drop)
        }
    }

    /// The picked volume with `a.dcm` replaced and `out/n.dcm` added.
    fn saved() -> (WebVolume, PathBuf) {
        let (volume, root) = picked();
        let temp = root.join(".a.dcm.sigiledit-tmp");
        volume
            .write_temp(&temp, &mut |out| Ok(out.write_all(b"A")?))
            .unwrap();
        volume.swap(&temp, &root.join("a.dcm")).unwrap();
        volume.create_dir_all(&root.join("out")).unwrap();
        volume
            .write_new(&root.join("out").join("n.dcm"), b"n")
            .unwrap();
        (volume, root)
    }

    #[test]
    fn a_flush_applies_each_change_and_commit_takes_the_stamps() {
        let (volume, root) = saved();
        let sink = FakeSink::default();
        let written = ready(flush(&volume.changes(), &sink)).unwrap();
        assert_eq!(
            *sink.calls.borrow(),
            [
                Call::CreateFolder(root.join("out")),
                Call::Create(root.join("out").join("n.dcm"), b"n".to_vec()),
                Call::Write(root.join("a.dcm"), b"A".to_vec()),
            ]
        );
        volume.commit(&written);
        assert!(volume.changes().is_empty());
        assert_eq!(
            FileSource::stamp(&volume, &root.join("a.dcm"))
                .unwrap()
                .modified,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(2))
        );
    }

    // SE-38's rule on the browser: a write that fails part way leaves the
    // folders as they were.
    #[test]
    fn a_failed_flush_undoes_what_it_applied_newest_first() {
        let (volume, root) = saved();
        let sink = FakeSink {
            fail: Some(2),
            ..FakeSink::default()
        };
        let error = ready(flush(&volume.changes(), &sink)).unwrap_err();
        assert_eq!(error.path, root.join("a.dcm"));
        assert_eq!(error.error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.not_undone.is_empty());
        assert_eq!(
            error.to_string(),
            "Couldn't write a.dcm: permission denied, while writing it to your folder. \
             No file was changed, and your edits are still pending."
        );
        assert_eq!(
            sink.calls.borrow()[3..],
            [
                Call::RemoveFile(root.join("out").join("n.dcm")),
                Call::RemoveFolder(root.join("out")),
            ]
        );
        volume.rollback();
        assert!(volume.changes().is_empty());
        assert_eq!(volume.read(&root.join("a.dcm")).unwrap(), b"a");
        assert!(!SaveFs::exists(&volume, &root.join("out")));
    }

    #[test]
    fn a_replaced_or_removed_file_is_put_back_from_its_old_bytes() {
        let (volume, root) = picked();
        let temp = root.join(".a.dcm.sigiledit-tmp");
        volume
            .write_temp(&temp, &mut |out| Ok(out.write_all(b"A")?))
            .unwrap();
        volume.swap(&temp, &root.join("a.dcm")).unwrap();
        volume.remove_file(&root.join("b.dcm")).unwrap();
        volume.remove_file(&root.join("sub").join("c.dcm")).unwrap();
        // Replace a, remove b, then fail removing c.
        let sink = FakeSink {
            fail: Some(2),
            ..FakeSink::default()
        };
        let error = ready(flush(&volume.changes(), &sink)).unwrap_err();
        assert!(error.not_undone.is_empty());
        assert_eq!(
            sink.calls.borrow()[3..],
            [
                Call::Create(root.join("b.dcm"), b"b".to_vec()),
                Call::Write(root.join("a.dcm"), b"a".to_vec()),
            ]
        );
    }

    // A file a failed flush put back has a new stamp; the next save of
    // the same change must not take it for a file changed outside the app.
    #[test]
    fn a_save_after_a_failed_flush_writes_the_files_it_put_back() {
        let (volume, root) = picked();
        let replace = |name: &str, bytes: &'static [u8]| {
            let temp = root.join(format!(".{name}.sigiledit-tmp"));
            volume
                .write_temp(&temp, &mut |out| Ok(out.write_all(bytes)?))
                .unwrap();
            volume.swap(&temp, &root.join(name)).unwrap();
        };
        let save = |volume: &WebVolume| {
            replace("a.dcm", b"A");
            replace("b.dcm", b"B");
            volume.remove_file(&root.join("sub").join("c.dcm")).unwrap();
        };
        // Replace a, replace b, then fail removing c: b and a are put back.
        save(&volume);
        let sink = FakeSink {
            fail: Some(2),
            ..FakeSink::default()
        };
        let error = ready(flush(&volume.changes(), &sink)).unwrap_err();
        assert!(error.not_undone.is_empty());
        let put_back: Vec<_> = error
            .put_back
            .iter()
            .map(|(path, _)| path.clone())
            .collect();
        assert_eq!(put_back, [root.join("b.dcm"), root.join("a.dcm")]);
        volume.restamp(&error.put_back);
        volume.rollback();

        // The cause is fixed and the same save is made again.
        let sink = FakeSink { fail: None, ..sink };
        save(&volume);
        let written = ready(flush(&volume.changes(), &sink)).unwrap();
        volume.commit(&written);
        assert!(volume.changes().is_empty());
        assert_eq!(volume.read(&root.join("a.dcm")).unwrap(), b"A");
        assert_eq!(
            sink.calls.borrow()[5..],
            [
                Call::Write(root.join("a.dcm"), b"A".to_vec()),
                Call::Write(root.join("b.dcm"), b"B".to_vec()),
                Call::RemoveFile(root.join("sub").join("c.dcm")),
            ]
        );
    }

    #[test]
    fn what_could_not_be_undone_is_named() {
        let (volume, root) = saved();
        let sink = FakeSink {
            fail: Some(2),
            broken: true,
            ..FakeSink::default()
        };
        let error = ready(flush(&volume.changes(), &sink)).unwrap_err();
        let names: Vec<_> = error
            .not_undone
            .iter()
            .map(|(path, _)| path.clone())
            .collect();
        assert_eq!(names, [root.join("out").join("n.dcm"), root.join("out")]);
        assert_eq!(
            error.to_string(),
            "Couldn't write a.dcm: permission denied, while writing it to your folder. \
             These could not be put back as they were: n.dcm (permission denied), \
             out (permission denied). Your edits are still pending."
        );
    }

    fn at(secs: u64) -> Option<SystemTime> {
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
    }

    // Picking a folder already read reads it again: the volume then holds
    // what is on disk now, not what was read the first time.
    #[test]
    fn a_folder_read_again_holds_what_is_on_disk_now() {
        let (volume, root) = picked();
        let other = volume.new_root("MR");
        volume.load(
            &other.join("m.dcm"),
            Loaded::File {
                bytes: b"m".to_vec(),
                modified: None,
            },
        );
        // Changed outside the app: a.dcm rewritten, b.dcm and sub/ gone,
        // new/d.dcm added.
        volume.reload(
            &root,
            vec![
                (
                    root.join("a.dcm"),
                    Loaded::File {
                        bytes: b"a2".to_vec(),
                        modified: at(9),
                    },
                ),
                (root.join("new"), Loaded::Folder),
                (
                    root.join("new").join("d.dcm"),
                    Loaded::File {
                        bytes: b"d".to_vec(),
                        modified: None,
                    },
                ),
            ],
        );
        assert_eq!(volume.read(&root.join("a.dcm")).unwrap(), b"a2");
        assert_eq!(
            FileSource::stamp(&volume, &root.join("a.dcm")).unwrap(),
            FileStamp {
                len: 2,
                modified: at(9)
            }
        );
        assert_eq!(
            FileSource::list(&volume, &root).unwrap(),
            [root.join("a.dcm"), root.join("new")]
        );
        assert_eq!(volume.read(&root.join("new").join("d.dcm")).unwrap(), b"d");
        assert!(!SaveFs::exists(&volume, &root.join("sub")));
        // Another root is not touched, and there is nothing to flush.
        assert_eq!(volume.read(&other.join("m.dcm")).unwrap(), b"m");
        assert!(volume.changes().is_empty());
    }

    // Read again, a folder inside the root changes only what is in it.
    #[test]
    fn a_subfolder_read_again_changes_only_what_is_in_it() {
        let (volume, root) = picked();
        let sub = root.join("sub");
        volume.reload(
            &sub,
            vec![(
                sub.join("c.dcm"),
                Loaded::File {
                    bytes: b"c2".to_vec(),
                    modified: at(5),
                },
            )],
        );
        assert_eq!(volume.read(&sub.join("c.dcm")).unwrap(), b"c2");
        assert_eq!(volume.read(&root.join("a.dcm")).unwrap(), b"a");
        assert!(SaveFs::exists(
            &volume,
            &root.join(BACKUP_FOLDER).join("old").join("a.dcm")
        ));
        assert!(volume.changes().is_empty());
    }

    // The thread's dead end: a file changed outside the app could never be
    // saved, as the volume kept its old stamp. Read again, the volume has
    // the new one, so the save engine sees the change (and offers *Reload
    // and re-apply edits*), and the flush's check passes.
    #[test]
    fn a_file_changed_outside_the_app_can_be_saved_once_read_again() {
        let (volume, root) = picked();
        let a = root.join("a.dcm");
        let outside = FileStamp {
            len: 2,
            modified: at(7),
        };
        let sink = FakeSink::default();
        sink.stamps.borrow_mut().insert(a.clone(), outside);
        let opened = FileSource::stamp(&volume, &a).unwrap();

        volume.reload(
            &root,
            vec![
                (
                    a.clone(),
                    Loaded::File {
                        bytes: b"a2".to_vec(),
                        modified: at(7),
                    },
                ),
                (
                    root.join("b.dcm"),
                    Loaded::File {
                        bytes: b"b".to_vec(),
                        modified: None,
                    },
                ),
            ],
        );
        assert_ne!(FileSource::stamp(&volume, &a).unwrap(), opened);

        let temp = root.join(".a.dcm.sigiledit-tmp");
        volume
            .write_temp(&temp, &mut |out| Ok(out.write_all(b"A")?))
            .unwrap();
        volume.swap(&temp, &a).unwrap();
        let written = ready(flush(&volume.changes(), &sink)).unwrap();
        volume.commit(&written);
        assert_eq!(
            *sink.calls.borrow(),
            [Call::Write(a.clone(), b"A".to_vec())]
        );
    }

    // A path a save has changed and not yet flushed or rolled back is left
    // as the save made it.
    #[test]
    fn reading_again_leaves_what_a_save_has_not_flushed() {
        let (volume, root) = saved();
        volume.reload(
            &root,
            vec![
                (
                    root.join("a.dcm"),
                    Loaded::File {
                        bytes: b"a2".to_vec(),
                        modified: at(3),
                    },
                ),
                (
                    root.join("b.dcm"),
                    Loaded::File {
                        bytes: b"b2".to_vec(),
                        modified: at(3),
                    },
                ),
            ],
        );
        assert_eq!(volume.read(&root.join("a.dcm")).unwrap(), b"A");
        assert_eq!(volume.read(&root.join("out").join("n.dcm")).unwrap(), b"n");
        assert_eq!(volume.read(&root.join("b.dcm")).unwrap(), b"b2");
        let paths: Vec<PathBuf> = volume
            .changes()
            .iter()
            .map(|step| step.path().to_path_buf())
            .collect();
        assert_eq!(
            paths,
            [
                root.join("out"),
                root.join("out").join("n.dcm"),
                root.join("a.dcm"),
            ]
        );
    }
}
