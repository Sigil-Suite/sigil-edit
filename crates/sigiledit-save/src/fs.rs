// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The disk, as a save reaches it: one call per step, so that a failure can
//! be made to happen at any step in the tests.
//!
//! Nothing here overwrites a file but [`SaveFs::swap`] and the app's own
//! private files, written with [`SaveFs::write_private`]: a temporary file,
//! a backup and an exported change log are always created new, and fail
//! when their name is taken.
//!
//! The journal (9.6; [`crate::journal`]) and the change log kept in the
//! app's data folder (9.5) hold paths and values of patient files, so
//! [`StdSaveFs`] keeps them as private as the recovery file beside them:
//! on unix, the folders it creates are `0700` and the files are `0600`.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use sigiledit_dicom::{ReadSeek, WriteError};
use sigiledit_model::FileStamp;

/// What a save does to the disk.
pub trait SaveFs {
    /// The length and modification time of the file at `path`.
    fn stamp(&self, path: &Path) -> io::Result<FileStamp>;
    /// The names in the folder `dir`; none when there is no such folder.
    fn list(&self, dir: &Path) -> io::Result<Vec<String>>;
    /// Whether anything is at `path`.
    fn exists(&self, path: &Path) -> bool;
    /// The file at `path`, for reading the Pixel Data a header-first file
    /// copies from it.
    fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>>;
    /// Creates the file `temp`, which must not exist, writes it with
    /// `write`, and makes sure it is on disk before returning.
    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
    ) -> Result<(), WriteError>;
    /// Creates the folder `dir` and every folder above it that is missing.
    fn create_dir_all(&self, dir: &Path) -> io::Result<()>;
    /// Copies the file `from` to `to`, which must not exist, keeping its
    /// modification time: so a file restored from its backup is as it was,
    /// and not taken for a change on disk.
    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Puts the file `temp` in place of `target`, in one step.
    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()>;
    /// Removes the file at `path`.
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Removes the empty folder `dir`.
    fn remove_dir(&self, dir: &Path) -> io::Result<()>;
    /// The file at `path`, to read it back whole: a temporary file being
    /// verified, or a file whose digest the next launch checks.
    fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>>;
    /// Writes the journal at `path` whole, as `bytes`, creating its folder
    /// if needed: to a file beside it, made sure to be on disk, then
    /// renamed over it, so the journal is never half written. The same as
    /// [`SaveFs::write_private`].
    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Writes the file at `path` whole, as `bytes`, as private as the
    /// recovery file, creating its folder if needed: to a file beside it,
    /// made sure to be on disk, then renamed over it, so it is never half
    /// written. The journal and the change log kept in the app's data
    /// folder are written so.
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Creates the file `path`, which must not exist, as `bytes`, and makes
    /// sure it is on disk: an exported change log, which never replaces a
    /// file.
    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// The journal at `path`; `None` when there is none.
    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;
    /// Removes the journal at `path`; nothing when there is none.
    fn remove_journal(&self, path: &Path) -> io::Result<()>;
}

/// The real disk, through `std::fs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct StdSaveFs;

impl SaveFs for StdSaveFs {
    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        Ok(FileStamp::of(&std::fs::metadata(path)?))
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        entries
            .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
            .collect()
    }

    fn exists(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    fn open_source(&self, path: &Path) -> io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(BufReader::new(File::open(path)?)))
    }

    fn write_temp(
        &self,
        temp: &Path,
        write: &mut dyn FnMut(&mut dyn Write) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        let file = OpenOptions::new().write(true).create_new(true).open(temp)?;
        let mut out = BufWriter::new(file);
        write(&mut out)?;
        let file = out.into_inner().map_err(|error| error.into_error())?;
        file.sync_all()?;
        Ok(())
    }

    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)
    }

    fn copy_backup(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut source = File::open(from)?;
        let modified = source.metadata()?.modified();
        let mut copy = OpenOptions::new().write(true).create_new(true).open(to)?;
        // The copy is closed when this returns, before a part copy is
        // removed, as Windows asks.
        let copied = (move || {
            io::copy(&mut source, &mut copy)?;
            if let Ok(modified) = modified {
                copy.set_modified(modified)?;
            }
            copy.sync_all()
        })();
        if copied.is_err() {
            // A part copy is removed, so the folders made for it can be
            // removed too.
            let _ = std::fs::remove_file(to);
        }
        copied
    }

    fn swap(&self, temp: &Path, target: &Path) -> io::Result<()> {
        // The new file keeps the original's permissions, as far as the
        // platform can tell them.
        if let Ok(metadata) = std::fs::metadata(target) {
            let _ = std::fs::set_permissions(temp, metadata.permissions());
        }
        std::fs::rename(temp, target)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn remove_dir(&self, dir: &Path) -> io::Result<()> {
        std::fs::remove_dir(dir)
    }

    fn read_back(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(BufReader::new(File::open(path)?)))
    }

    fn write_journal(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_private(path, bytes)
    }

    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let folder = path
            .parent()
            .ok_or_else(|| io::Error::other("the path has no folder"))?;
        create_private_dir(folder)?;
        let mut name = path
            .file_name()
            .map(OsString::from)
            .ok_or_else(|| io::Error::other("the path has no name"))?;
        name.push(".tmp");
        let temp = folder.join(name);
        let written = (|| {
            let mut file = create_private_file(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()
            // The handle is dropped here, before the rename: Windows cannot
            // rename an open file.
        })();
        written
            .and_then(|()| std::fs::rename(&temp, path))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&temp);
            })
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(bytes)?;
        file.sync_all()
        // The handle is dropped on return.
    }

    fn read_journal(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn remove_journal(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Creates `folder` and its parents; on unix, the folders it creates are
/// `0700`, the user's alone.
fn create_private_dir(folder: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder)
}

/// Creates or empties the file at `path` to write; on unix, `0600`, even
/// when it was there before with another mode.
fn create_private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
    #[cfg(not(unix))]
    options.open(path)
}

/// The folders from `dir` up that do not exist yet, the deepest first: what
/// creating `dir` makes, and what to remove to undo it.
pub(crate) fn missing_folders(fs: &dyn SaveFs, dir: &Path) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    let mut at = Some(dir);
    while let Some(folder) = at {
        if folder.as_os_str().is_empty() || fs.exists(folder) {
            break;
        }
        missing.push(folder.to_path_buf());
        at = folder.parent();
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own under the system's temporary folder.
    struct Dir(PathBuf);

    impl Dir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("sigiledit-save-fs-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_temporary_file_and_a_backup_never_overwrite() {
        let dir = Dir::new("never-overwrite");
        let fs = StdSaveFs;
        let target = dir.0.join("a.dcm");
        std::fs::write(&target, b"old").unwrap();
        let temp = dir.0.join(".a.dcm.sigiledit-tmp");
        fs.write_temp(&temp, &mut |out| Ok(out.write_all(b"new")?))
            .unwrap();
        assert!(
            fs.write_temp(&temp, &mut |out| Ok(out.write_all(b"again")?))
                .is_err()
        );
        let backup = dir.0.join("backup").join("a.dcm");
        assert_eq!(
            missing_folders(&fs, backup.parent().unwrap()),
            [dir.0.join("backup")]
        );
        fs.create_dir_all(backup.parent().unwrap()).unwrap();
        fs.copy_backup(&target, &backup).unwrap();
        assert!(fs.copy_backup(&target, &backup).is_err());
        assert_eq!(std::fs::read(&backup).unwrap(), b"old");

        fs.swap(&temp, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!fs.exists(&temp));
        assert_eq!(fs.stamp(&target).unwrap().len, 3);
        let mut names = fs.list(&dir.0).unwrap();
        names.sort();
        assert_eq!(names, ["a.dcm", "backup"]);
        assert!(fs.list(&dir.0.join("nowhere")).unwrap().is_empty());
    }

    #[test]
    fn a_file_reads_back_and_the_journal_is_replaced_whole_and_removed() {
        let dir = Dir::new("journal");
        let fs = StdSaveFs;
        let file = dir.0.join("a.dcm");
        std::fs::write(&file, b"bytes").unwrap();
        let mut read = Vec::new();
        fs.read_back(&file).unwrap().read_to_end(&mut read).unwrap();
        assert_eq!(read, b"bytes");
        assert!(fs.read_back(&dir.0.join("none")).is_err());

        let journal = dir.0.join("data").join("save-journal.json");
        assert_eq!(fs.read_journal(&journal).unwrap(), None);
        fs.remove_journal(&journal).unwrap();
        fs.write_journal(&journal, b"first").unwrap();
        fs.write_journal(&journal, b"second").unwrap();
        assert_eq!(
            fs.read_journal(&journal).unwrap().as_deref(),
            Some(&b"second"[..])
        );
        let mut names = fs.list(&dir.0.join("data")).unwrap();
        names.sort();
        assert_eq!(names, ["save-journal.json"], "no file left beside it");
        fs.remove_journal(&journal).unwrap();
        assert_eq!(fs.read_journal(&journal).unwrap(), None);
    }

    // @req-9.6: the journal names patient files, so only the user can read
    // it, as the recovery file beside it.
    #[cfg(unix)]
    #[test]
    fn the_journal_and_its_folder_are_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("journal-private");
        let folder = dir.0.join("data");
        let journal = folder.join("save-journal.json");
        StdSaveFs.write_journal(&journal, b"{}").unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&journal), 0o600);
        assert_eq!(mode(&folder), 0o700);
    }

    // @req-9.5: the change log kept in the data folder is as private as
    // the journal beside it.
    #[cfg(unix)]
    #[test]
    fn a_private_file_and_its_folder_are_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("private");
        let folder = dir.0.join("data");
        let log = folder.join("changelog-20261207-140200.json");
        StdSaveFs.write_private(&log, b"{}").unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&log), 0o600);
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(std::fs::read(&log).unwrap(), b"{}");
    }

    #[test]
    fn a_new_file_never_overwrites() {
        let dir = Dir::new("write-new");
        let fs = StdSaveFs;
        let path = dir.0.join("changelog.csv");
        fs.write_new(&path, b"first").unwrap();
        let error = fs.write_new(&path, b"second").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        // The handle is closed: the file can be removed, on Windows too.
        std::fs::remove_file(&path).unwrap();
    }
}
