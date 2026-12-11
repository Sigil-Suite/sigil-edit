// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Windows: how the bridge finds the app's named pipe (12.1).
//!
//! Pipe names are machine-wide, so a fixed name could be created first by
//! another account on the machine, which would then pose as SigilEdit to
//! the bridge. So the app names its pipe at random each time it starts
//! listening, `\\.\pipe\sigiledit-mcp-<32 hex digits>` (128 bits from the
//! operating system's cryptographic source), and writes that name to
//! [`NameFile`], `%LOCALAPPDATA%\SigilEdit\mcp-pipe-name`, which only the
//! user can read: the folder is in the user's own profile, whose access
//! list the file inherits. The bridge reads the name from it, and never
//! falls back to a fixed name. Another account cannot take a name it does
//! not know, and once the pipe exists its access list keeps other accounts
//! from adding instances of it.
//!
//! - The name is written only once the pipe exists ([`claim`]), through a
//!   temporary file and a rename, and is deleted when the app stops
//!   listening or exits ([`Published`]).
//! - While it listens, the app holds the file open so that nobody else can
//!   open it for writing ([`Published`]); the operating system lets go of
//!   it when the app ends, however it ends. A file nobody holds is stale:
//!   a copy that crashed, was killed or was ended by a logoff left it, and
//!   another account may have seen its name in the pipe listing and made
//!   that pipe since. So a file is trusted only while it is held: the
//!   bridge refuses a stale file ([`NameFile::read`]), and says SigilEdit
//!   is not running, and [`claim`] replaces it with a new random name,
//!   whether or not the pipe it names is live. A name is never reused.
//! - While another copy of SigilEdit holds the file, a second copy starts
//!   no pipe and leaves the file alone ([`OTHER_WINDOW_MESSAGE`]).
//!
//! On Windows the file is held by a share mode that lets others read it
//! but not write it, and "held" means opening it for writing fails with a
//! sharing violation. Other systems have no share modes; there a shared
//! lock stands for it, and "held" means an exclusive lock is refused. The
//! pipe is Windows' alone, but nothing here is Windows-only code, so the
//! rules are tested on every system.

use std::ffi::OsString;
use std::fs;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The start of every pipe name.
pub const PIPE_PREFIX: &str = r"\\.\pipe\sigiledit-mcp-";

/// The name file's name.
pub const NAME_FILE: &str = "mcp-pipe-name";

/// Why a second copy of SigilEdit does not listen for agents.
pub const OTHER_WINDOW_MESSAGE: &str = "agent access is on in another SigilEdit window";

/// A new pipe name: [`PIPE_PREFIX`] and 128 random bits from the operating
/// system's cryptographic source, in 32 lowercase hex digits.
pub fn random_pipe_name() -> io::Result<String> {
    let mut bits = [0u8; 16];
    getrandom::fill(&mut bits)
        .map_err(|error| io::Error::other(format!("no random numbers for the pipe: {error}")))?;
    Ok(pipe_name_from(bits))
}

/// The pipe name for the 128 bits `bits`.
fn pipe_name_from(bits: [u8; 16]) -> String {
    let mut name = String::from(PIPE_PREFIX);
    for byte in bits {
        name.push_str(&format!("{byte:02x}"));
    }
    name
}

/// Whether `name` is a pipe name [`random_pipe_name`] could give.
pub fn is_pipe_name(name: &str) -> bool {
    name.strip_prefix(PIPE_PREFIX).is_some_and(|hex| {
        hex.len() == 32
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The name file's path, read from the environment through `var`:
/// `%LOCALAPPDATA%\SigilEdit\mcp-pipe-name`. `None` when `LOCALAPPDATA` is
/// not set or is empty.
pub fn name_file_path(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    var("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(|dir| PathBuf::from(dir).join("SigilEdit").join(NAME_FILE))
}

/// The file the app writes its pipe's name to, and the bridge reads it
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameFile {
    path: PathBuf,
}

impl NameFile {
    /// The name file at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The user's name file; `None` when the environment names no folder
    /// for it.
    pub fn for_user() -> Option<Self> {
        name_file_path(|name| std::env::var_os(name)).map(Self::new)
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The pipe name the file holds, while a running SigilEdit holds the
    /// file; `None` when there is no file, it holds no pipe name, or
    /// nobody holds it (it is stale).
    pub fn read(&self) -> Option<String> {
        match holder(&self.path) {
            Ok(Holder::Held) => self.name(),
            _ => None,
        }
    }

    /// The pipe name the file holds, whoever holds it.
    fn name(&self) -> Option<String> {
        let text = fs::read_to_string(&self.path).ok()?;
        let name = text.trim();
        is_pipe_name(name).then(|| name.to_owned())
    }

    /// Writes `name` to the file, through a temporary file renamed over it,
    /// so a reader sees the old name or the new one whole, and holds it
    /// from before the rename until the [`Published`] is dropped, which
    /// removes it.
    pub fn publish(&self, name: &str) -> io::Result<Published> {
        let folder = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("the name file's path has no folder"))?;
        fs::create_dir_all(folder)?;
        let temporary = self
            .path
            .with_file_name(format!("{NAME_FILE}.{}.tmp", std::process::id()));
        let written = (|| {
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            #[cfg(windows)]
            std::os::windows::fs::OpenOptionsExt::share_mode(
                &mut options,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
            );
            let mut file = options.open(&temporary)?;
            file.write_all(name.as_bytes())?;
            file.sync_all()?;
            #[cfg(not(windows))]
            file.lock_shared()?;
            fs::rename(&temporary, &self.path)?;
            Ok(file)
        })();
        match written {
            Ok(held) => Ok(Published {
                file: self.clone(),
                name: name.to_owned(),
                _held: held,
            }),
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                Err(error)
            }
        }
    }
}

/// Windows' `FILE_SHARE_READ`: others may open the held file to read it.
#[cfg(windows)]
const FILE_SHARE_READ: u32 = 0x1;
/// Windows' `FILE_SHARE_DELETE`: the held file may be renamed and removed.
#[cfg(windows)]
const FILE_SHARE_DELETE: u32 = 0x4;
/// Windows' `ERROR_SHARING_VIOLATION`.
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

/// Whether a running SigilEdit holds a name file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    /// There is no file.
    Missing,
    /// The file is there and nobody holds it: it is stale.
    Free,
    /// A running SigilEdit holds the file.
    Held,
}

/// Whether the file at `path` is held ([`NameFile::publish`]): on Windows,
/// it cannot be opened for writing; elsewhere, an exclusive lock on it is
/// refused.
fn holder(path: &Path) -> io::Result<Holder> {
    #[cfg(windows)]
    let opened = fs::OpenOptions::new().write(true).open(path);
    #[cfg(not(windows))]
    let opened = File::open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Holder::Missing),
        #[cfg(windows)]
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => {
            return Ok(Holder::Held);
        }
        Err(error) => return Err(error),
    };
    // `file` is closed on return, which lets go of any lock taken on it.
    Ok(if refuses_lock(&file)? {
        Holder::Held
    } else {
        Holder::Free
    })
}

/// Whether an exclusive lock on `file` is refused, because another holds a
/// lock on it. A lock this takes lasts until `file` is closed.
#[cfg(not(windows))]
fn refuses_lock(file: &File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}

/// Never: on Windows a held file is one that cannot be opened for writing,
/// so `file`, opened for writing, is not held.
#[cfg(windows)]
fn refuses_lock(_file: &File) -> io::Result<bool> {
    Ok(false)
}

/// A pipe name written to the name file, which is held while this lives.
/// Dropping it removes the file, unless it names another pipe by then, and
/// lets go of it.
#[derive(Debug)]
pub struct Published {
    file: NameFile,
    name: String,
    _held: File,
}

impl Published {
    /// The pipe name written.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for Published {
    fn drop(&mut self) {
        if self.file.name().as_deref() == Some(self.name.as_str()) {
            let _ = fs::remove_file(&self.file.path);
        }
    }
}

/// Starts the app's pipe: refused, leaving `file` alone, while another
/// copy of SigilEdit holds `file`. Otherwise makes a new random name,
/// creates the pipe with `create`, and only then writes the name to `file`
/// and holds it, replacing a stale file whatever pipe it names. Gives what
/// `create` made and the name written.
pub fn claim<T>(
    file: &NameFile,
    create: impl FnOnce(&str) -> io::Result<T>,
) -> io::Result<(T, Published)> {
    if holder(file.path())? == Holder::Held {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            OTHER_WINDOW_MESSAGE,
        ));
    }
    let name = random_pipe_name()?;
    let created = create(&name)?;
    let published = file.publish(&name)?;
    Ok((created, published))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn folder(test: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-mcp-name-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    // @req-12.1 @unit: a pipe name is the prefix and 32 hex digits of 128
    // random bits, different each time.
    #[test]
    fn pipe_names_are_random_and_hex() {
        let first = random_pipe_name().unwrap();
        let second = random_pipe_name().unwrap();
        assert_ne!(first, second);
        for name in [&first, &second] {
            assert!(name.starts_with(PIPE_PREFIX), "{name}");
            assert_eq!(name.len(), PIPE_PREFIX.len() + 32, "{name}");
            assert!(is_pipe_name(name), "{name}");
        }
        assert_eq!(
            pipe_name_from([0xab; 16]),
            format!("{PIPE_PREFIX}{}", "ab".repeat(16))
        );
        assert!(!is_pipe_name(&format!("{PIPE_PREFIX}{}", "A".repeat(32))));
        assert!(!is_pipe_name(&format!("{PIPE_PREFIX}{}", "a".repeat(31))));
        assert!(!is_pipe_name(r"\\.\pipe\sigiledit-mcp-CLINIC-jo"));
        assert!(!is_pipe_name(&format!(
            r"\\.\pipe\other-{}",
            "a".repeat(32)
        )));
    }

    #[test]
    fn the_name_file_is_in_local_app_data() {
        let var = |value: &'static str| {
            move |name: &str| (name == "LOCALAPPDATA").then(|| OsString::from(value))
        };
        assert_eq!(
            name_file_path(var(r"C:\Users\jo\AppData\Local")),
            Some(
                Path::new(r"C:\Users\jo\AppData\Local")
                    .join("SigilEdit")
                    .join("mcp-pipe-name")
            )
        );
        assert_eq!(name_file_path(var("")), None);
        assert_eq!(name_file_path(|_| None), None);
    }

    // @req-12.1 @unit: the name is written only after the pipe exists, by a
    // whole-file rename, and removed when the app stops listening.
    #[test]
    fn the_name_is_written_after_the_pipe_and_removed_after() {
        let dir = folder("claim");
        let file = NameFile::new(dir.join("SigilEdit").join(NAME_FILE));
        let created = Cell::new(None);
        let (pipe, published) = claim(&file, |name| {
            assert!(!file.path().exists(), "the pipe comes first");
            created.set(Some(name.to_owned()));
            Ok(name.to_owned())
        })
        .unwrap();
        assert_eq!(created.take().as_deref(), Some(pipe.as_str()));
        assert_eq!(published.name(), pipe);
        assert_eq!(holder(file.path()).unwrap(), Holder::Held);
        assert_eq!(file.read().as_deref(), Some(pipe.as_str()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(file.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let left: Vec<_> = fs::read_dir(dir.join("SigilEdit"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, [OsString::from(NAME_FILE)], "no temporary file left");
        drop(published);
        assert!(!file.path().exists(), "removed when listening stops");
        let _ = fs::remove_dir_all(&dir);
    }

    // @req-12.1 @unit: a pipe that cannot be made leaves no name behind.
    #[test]
    fn a_pipe_that_fails_writes_no_name() {
        let dir = folder("fails");
        let file = NameFile::new(dir.join(NAME_FILE));
        let failed = claim(&file, |_| -> io::Result<()> {
            Err(io::Error::other("refused"))
        });
        assert!(failed.is_err());
        assert!(!file.path().exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Writes `text` to `path` and holds the file, as a running SigilEdit
    /// does, until the handle given is dropped.
    fn hold(path: &Path, text: &str) -> File {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(
            &mut options,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
        );
        let file = options.open(path).unwrap();
        #[cfg(not(windows))]
        file.lock_shared().unwrap();
        file
    }

    // @req-12.1 @unit: while another copy holds the file, a second copy
    // starts no pipe and leaves the file alone.
    #[test]
    fn a_second_copy_leaves_the_file_alone() {
        let dir = folder("second");
        let file = NameFile::new(dir.join(NAME_FILE));
        let first = file.publish(&random_pipe_name().unwrap()).unwrap();
        let refused = claim(&file, |_| -> io::Result<()> {
            panic!("a second copy starts no pipe")
        })
        .err()
        .unwrap();
        assert_eq!(refused.kind(), io::ErrorKind::AddrInUse);
        assert_eq!(refused.to_string(), OTHER_WINDOW_MESSAGE);
        assert_eq!(file.read().as_deref(), Some(first.name()));
        drop(first);
        let _ = fs::remove_dir_all(&dir);
    }

    // @req-12.1 @unit: a file nobody holds, as a copy that crashed leaves
    // it, is never trusted, even while the pipe it names is live (another
    // account may have made it): the bridge refuses it, and `claim`
    // replaces it with a new name without asking whether the pipe is live.
    #[test]
    fn a_stale_file_is_never_trusted() {
        let dir = folder("stale");
        let file = NameFile::new(dir.join(NAME_FILE));
        fs::create_dir_all(&dir).unwrap();
        let stale = random_pipe_name().unwrap();
        fs::write(file.path(), &stale).unwrap();
        assert_eq!(holder(file.path()).unwrap(), Holder::Free);
        assert_eq!(file.read(), None, "the bridge refuses a stale file");

        let (made, published) = claim(&file, |name| Ok(name.to_owned())).unwrap();
        assert_ne!(made, stale, "a name is never reused");
        assert_eq!(published.name(), made);
        assert_eq!(file.read().as_deref(), Some(made.as_str()));
        drop(published);
        assert!(!file.path().exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // @req-12.1 @unit: the bridge reads only a pipe name, only from a held
    // file; a copy that stops leaves a file another copy wrote alone.
    #[test]
    fn only_a_pipe_name_is_read() {
        let dir = folder("read");
        let file = NameFile::new(dir.join(NAME_FILE));
        assert_eq!(holder(file.path()).unwrap(), Holder::Missing);
        assert_eq!(file.read(), None, "no file");
        // Each file is held until the end of its block.
        {
            let _held = hold(file.path(), r"\\.\pipe\sigiledit-mcp-CLINIC-jo");
            assert_eq!(file.read(), None, "not a random name");
        }
        let name = random_pipe_name().unwrap();
        {
            let _held = hold(file.path(), &format!("{name}\r\n"));
            assert_eq!(holder(file.path()).unwrap(), Holder::Held);
            assert_eq!(file.read(), Some(name.clone()), "a held file is trusted");
        }
        assert_eq!(file.read(), None, "nobody holds it now");

        let older = file.publish(&random_pipe_name().unwrap()).unwrap();
        let newer = file.publish(&name).unwrap();
        drop(older);
        assert_eq!(file.read().as_deref(), Some(newer.name()));
        drop(newer);
        assert!(!file.path().exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
