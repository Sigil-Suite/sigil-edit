// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading what the user opens (requirement 2.1): single files, folders,
//! zip archives and DICOMDIR, into header-first [`DicomFile`]s and a list of
//! the files skipped, each with its reason.
//!
//! - A folder is read recursively, in name order. A folder already visited
//!   (by its canonical path) is not entered again, so symbolic-link loops
//!   end.
//! - A zip archive (a file named `*.zip`, or a file given directly that
//!   starts `PK\x03\x04`) is read whole into memory, and each of its entries
//!   parsed from there: nothing is extracted or written to disk. A zip in a
//!   folder is opened; a zip inside a zip is not, and is skipped as any
//!   other entry that is not a Part 10 file. An entry larger than
//!   [`ZIP_ENTRY_CAP`] once uncompressed, by its declared size or by what
//!   it inflates to, is skipped without being read past the cap.
//! - A DICOMDIR given directly opens the files its records reference. One
//!   found in a folder or a zip is left out: it is not an instance, and is
//!   neither loaded, counted nor listed.
//! - Every other file is parsed header-first; only Part 10 files open.
//! - In a folder, a save's own leftovers are passed over, neither loaded nor
//!   listed: a [`BACKUP_FOLDER`] with everything in it, and any file or
//!   folder whose name ends [`TEMP_SUFFIX`]. Named directly, they open as
//!   anything else does.
//!
//! Each file on disk is stamped ([`FileStamp`]: its length and modification
//! time) before it is parsed, so that a save can tell a file changed on disk
//! since it was opened (requirement 9.1). Every DICOMDIR on disk an open
//! meets, given or found in a folder, is listed in the [`LoadBatch`].
//!
//! Files are read through a [`FileSource`], so the rules are tested on an
//! in-memory file system; [`StdFs`] is the real one.

use std::collections::HashSet;
use std::fmt;
use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use sigiledit_dicom::{DataSet, DicomFile, LoadError, LoadMode, SkipReason, Value};

use crate::workspace::Location;

/// Media Storage Directory Storage: the SOP class of a DICOMDIR.
pub const MEDIA_STORAGE_DIRECTORY_STORAGE: &str = "1.2.840.10008.1.3.10";

/// (0002,0002) Media Storage SOP Class UID.
const MEDIA_STORAGE_SOP_CLASS_UID: u32 = 0x0002_0002;
/// (0004,1220) Directory Record Sequence.
const DIRECTORY_RECORD_SEQUENCE: u32 = 0x0004_1220;
/// (0004,1500) Referenced File ID.
const REFERENCED_FILE_ID: u32 = 0x0004_1500;

/// The most a zip entry is read to, uncompressed: far above any real DICOM
/// file, and low enough that a zip bomb or a mislabelled entry cannot use up
/// memory. A larger entry is skipped as [`OpenSkipReason::TooLargeInZip`].
pub const ZIP_ENTRY_CAP: u64 = 2 * 1024 * 1024 * 1024;

/// The first bytes of a zip archive's first local file header.
const ZIP_MAGIC: [u8; 4] = *b"PK\x03\x04";

/// The folder a save in place puts its backups in, in the deepest folder
/// the saved files share. A folder walk does not enter it.
pub const BACKUP_FOLDER: &str = ".sigiledit-backups";

/// What the name of a save's temporary file or folder ends with. A folder
/// walk passes over it.
pub const TEMP_SUFFIX: &str = ".sigiledit-tmp";

/// Whether `path`, found in a folder, is a save's own: its backup folder or
/// a temporary file or folder. Compared ignoring case, as the Windows and
/// macOS file systems compare names.
fn made_by_save(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let name = name.to_string_lossy().to_lowercase();
    name == BACKUP_FOLDER || name.ends_with(TEMP_SUFFIX)
}

/// What is at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// A file, or anything else that can be read as one.
    File,
    /// A folder.
    Folder,
}

/// A file opened for reading: [`Read`], [`Seek`] and [`Send`].
pub trait Source: Read + Seek + Send {}

impl<T: Read + Seek + Send + ?Sized> Source for T {}

/// Where files are read from. Following symbolic links is the source's
/// own business; [`FileSource::canonical`] tells where a path ends up.
pub trait FileSource: Send + Sync {
    /// What `path` is. Fails when nothing is there.
    fn kind(&self, path: &Path) -> io::Result<EntryKind>;
    /// The paths in the folder `dir`, sorted by name.
    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>>;
    /// The whole of the file at `path`.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// The file at `path`, for reading from its start.
    fn open(&self, path: &Path) -> io::Result<Box<dyn Source>>;
    /// The canonical form of `path`: absolute, with links resolved.
    fn canonical(&self, path: &Path) -> io::Result<PathBuf>;
    /// The length and modification time of the file at `path`.
    fn stamp(&self, path: &Path) -> io::Result<FileStamp>;
}

/// What a file on disk was like when it was read: its length and, where the
/// file system keeps one, its modification time. Two stamps are equal only
/// when both are, so a file rewritten to the same length still differs by
/// its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileStamp {
    /// The length in bytes.
    pub len: u64,
    /// When it was last modified; `None` where the file system keeps no
    /// time.
    pub modified: Option<SystemTime>,
}

impl FileStamp {
    /// The stamp of `metadata`.
    pub fn of(metadata: &std::fs::Metadata) -> Self {
        FileStamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

/// The real file system, through `std::fs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct StdFs;

impl FileSource for StdFs {
    fn kind(&self, path: &Path) -> io::Result<EntryKind> {
        Ok(if std::fs::metadata(path)?.is_dir() {
            EntryKind::Folder
        } else {
            EntryKind::File
        })
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let mut paths = std::fs::read_dir(dir)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<Vec<_>>>()?;
        paths.sort();
        Ok(paths)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Source>> {
        // Header-first parsing makes many small reads.
        Ok(Box::new(BufReader::new(std::fs::File::open(path)?)))
    }

    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        Ok(FileStamp::of(&std::fs::metadata(path)?))
    }
}

/// Why a file was not opened. [`fmt::Display`] gives the text shown in the
/// Files skipped dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OpenSkipReason {
    /// The parser's reason: not Part 10, no File Meta Information, or
    /// truncated.
    Parse(SkipReason),
    /// The file could not be read.
    CouldNotRead,
    /// The zip archive, or this entry of it, could not be read: it is
    /// damaged, encrypted or compressed in a way that is not supported.
    CouldNotReadZip,
    /// The zip entry is larger than [`ZIP_ENTRY_CAP`] once uncompressed.
    TooLargeInZip,
    /// A DICOMDIR references the file, but it is not there.
    MissingFromDicomdir,
}

impl fmt::Display for OpenSkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenSkipReason::Parse(reason) => reason.fmt(f),
            OpenSkipReason::CouldNotRead => f.write_str("Could not read file"),
            OpenSkipReason::CouldNotReadZip => f.write_str("Could not read from zip archive"),
            OpenSkipReason::TooLargeInZip => f.write_str("Too large to read from zip archive"),
            OpenSkipReason::MissingFromDicomdir => f.write_str("Listed in DICOMDIR but not found"),
        }
    }
}

impl From<LoadError> for OpenSkipReason {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Skip(reason) => OpenSkipReason::Parse(reason),
            LoadError::Io(_) | LoadError::NotSeekable => OpenSkipReason::CouldNotRead,
        }
    }
}

/// A file that was not opened, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// Where it is.
    pub location: Location,
    /// Why it was not opened.
    pub reason: OpenSkipReason,
}

/// A file read and parsed, not yet in the workspace.
#[derive(Clone, Debug)]
pub struct Loaded {
    /// Where it was read from.
    pub location: Location,
    /// The file, parsed header-first.
    pub file: DicomFile,
    /// A zip entry's bytes, shared rather than copied; `None` for a disk
    /// file.
    pub bytes: Option<std::sync::Arc<[u8]>>,
    /// A disk file's stamp, taken before it was parsed; `None` for a zip
    /// entry.
    pub stamp: Option<FileStamp>,
}

/// Everything one [`read`] found, for [`crate::Workspace::add`].
#[derive(Clone, Debug)]
pub struct LoadBatch {
    /// The files that open, in the order found.
    pub loaded: Vec<Loaded>,
    /// The files that do not, in the order found.
    pub skipped: Vec<Skipped>,
    /// The one path given, or the deepest folder common to several.
    pub root: PathBuf,
    /// Every DICOMDIR on disk the read met, given or found in a folder, by
    /// canonical path: what a save that changes SOP Instance UIDs warns
    /// will no longer match.
    pub dicomdirs: Vec<PathBuf>,
}

/// Reads `paths` from `fs`, in order, by the rules in the module
/// documentation. Files at a location in `already_open`, or reached a
/// second time in this call, are passed over and counted nowhere.
pub fn read(paths: &[PathBuf], fs: &dyn FileSource, already_open: &HashSet<Location>) -> LoadBatch {
    read_capped(paths, fs, already_open, ZIP_ENTRY_CAP)
}

/// [`read`], with zip entries read to at most `zip_entry_cap` bytes.
fn read_capped(
    paths: &[PathBuf],
    fs: &dyn FileSource,
    already_open: &HashSet<Location>,
    zip_entry_cap: u64,
) -> LoadBatch {
    let mut reader = Reader {
        fs,
        zip_entry_cap,
        seen: already_open.clone(),
        visited: HashSet::new(),
        loaded: Vec::new(),
        skipped: Vec::new(),
        dicomdirs: Vec::new(),
    };
    for path in paths {
        reader.path(path);
    }
    LoadBatch {
        loaded: reader.loaded,
        skipped: reader.skipped,
        root: root(paths, fs),
        dicomdirs: reader.dicomdirs,
    }
}

/// What was opened, for the summary: the one path given, or the deepest
/// path all of them are under. Canonical where it can be.
pub fn root(paths: &[PathBuf], fs: &dyn FileSource) -> PathBuf {
    let canonical: Vec<PathBuf> = paths
        .iter()
        .map(|path| fs.canonical(path).unwrap_or_else(|_| path.clone()))
        .collect();
    let Some((first, rest)) = canonical.split_first() else {
        return PathBuf::new();
    };
    let mut common: Vec<Component> = first.components().collect();
    for path in rest {
        let shared = common
            .iter()
            .zip(path.components())
            .take_while(|(a, b)| **a == *b)
            .count();
        common.truncate(shared);
    }
    common.into_iter().collect()
}

/// The text of a string element, without its padding.
fn text(data_set: &DataSet, tag: u32) -> Option<String> {
    match &data_set.get(tag)?.value {
        Value::Bytes(bytes) => Some(
            String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned(),
        ),
        _ => None,
    }
}

/// Whether `file` is a DICOMDIR.
pub fn is_dicomdir(file: &DicomFile) -> bool {
    text(&file.meta, MEDIA_STORAGE_SOP_CLASS_UID).as_deref()
        == Some(MEDIA_STORAGE_DIRECTORY_STORAGE)
}

/// The Referenced File IDs of a DICOMDIR's records, in record order, each
/// as its path components. Records without one (patient, study, series)
/// are passed over.
pub fn referenced_files(dicomdir: &DicomFile) -> Vec<Vec<String>> {
    let Some(Value::Sequence(records)) = dicomdir
        .body
        .get(DIRECTORY_RECORD_SEQUENCE)
        .map(|element| &element.value)
    else {
        return Vec::new();
    };
    records
        .items
        .iter()
        .filter_map(|record| text(&record.data_set, REFERENCED_FILE_ID))
        .map(|id| {
            id.split('\\')
                .map(|part| part.trim_matches(|c| c == '\0' || c == ' ').to_owned())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|parts| !parts.is_empty())
        .collect()
}

/// Whether `path` is named like a zip archive.
fn named_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

/// Whether a reference component would leave the DICOMDIR's folder.
fn is_plain_component(part: &str) -> bool {
    let mut components = Path::new(part).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// One [`read`] in progress.
struct Reader<'a> {
    fs: &'a dyn FileSource,
    /// The most a zip entry is read to: [`ZIP_ENTRY_CAP`] but in tests.
    zip_entry_cap: u64,
    /// Locations open before this read, or reached in it.
    seen: HashSet<Location>,
    /// Folders entered, by canonical path.
    visited: HashSet<PathBuf>,
    loaded: Vec<Loaded>,
    skipped: Vec<Skipped>,
    /// The DICOMDIRs on disk met, in the order met.
    dicomdirs: Vec<PathBuf>,
}

impl Reader<'_> {
    fn skip(&mut self, location: Location, reason: OpenSkipReason) {
        self.skipped.push(Skipped { location, reason });
    }

    /// The canonical location of the disk file `path`, or `path` itself
    /// when it has none.
    fn disk_location(&self, path: &Path) -> Location {
        Location::Disk(
            self.fs
                .canonical(path)
                .unwrap_or_else(|_| path.to_path_buf()),
        )
    }

    /// Marks `location` as reached, and says whether it is new.
    fn first_visit(&mut self, location: &Location) -> bool {
        self.seen.insert(location.clone())
    }

    /// A path the user gave.
    fn path(&mut self, path: &Path) {
        match self.fs.kind(path) {
            Ok(EntryKind::Folder) => self.folder(path),
            Ok(EntryKind::File) => self.file(path, true),
            Err(_) => {
                let location = self.disk_location(path);
                if self.first_visit(&location) {
                    self.skip(location, OpenSkipReason::CouldNotRead);
                }
            }
        }
    }

    /// A folder, recursively, in name order.
    fn folder(&mut self, dir: &Path) {
        let canonical = self.fs.canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !self.visited.insert(canonical) {
            return;
        }
        let entries = match self.fs.list(dir) {
            Ok(entries) => entries,
            Err(_) => {
                let location = self.disk_location(dir);
                if self.first_visit(&location) {
                    self.skip(location, OpenSkipReason::CouldNotRead);
                }
                return;
            }
        };
        for entry in entries {
            if made_by_save(&entry) {
                continue;
            }
            match self.fs.kind(&entry) {
                Ok(EntryKind::Folder) => self.folder(&entry),
                Ok(EntryKind::File) => self.file(&entry, false),
                Err(_) => {
                    // Gone since it was listed, or a broken link.
                    let location = self.disk_location(&entry);
                    if self.first_visit(&location) {
                        self.skip(location, OpenSkipReason::CouldNotRead);
                    }
                }
            }
        }
    }

    /// A file on disk: a zip archive, a DICOMDIR or one file. `given` is
    /// whether the user named it, rather than it being found in a folder.
    fn file(&mut self, path: &Path, given: bool) {
        let location = self.disk_location(path);
        let Location::Disk(canonical) = &location else {
            unreachable!("a disk location");
        };
        let canonical = canonical.clone();
        if named_zip(path) {
            self.zip(path, canonical);
            return;
        }
        if self.seen.contains(&location) {
            return;
        }
        // Stamped before it is parsed, so that a change made during the
        // parse still shows as a change later.
        let stamp = match self.fs.stamp(path) {
            Ok(stamp) => stamp,
            Err(_) => {
                self.first_visit(&location);
                self.skip(location, OpenSkipReason::CouldNotRead);
                return;
            }
        };
        let mut source = match self.fs.open(path) {
            Ok(source) => source,
            Err(_) => {
                self.first_visit(&location);
                self.skip(location, OpenSkipReason::CouldNotRead);
                return;
            }
        };
        if given {
            match starts_like_zip(&mut source) {
                Ok(true) => {
                    drop(source);
                    self.zip(path, canonical);
                    return;
                }
                Ok(false) => {}
                Err(_) => {
                    self.first_visit(&location);
                    self.skip(location, OpenSkipReason::CouldNotRead);
                    return;
                }
            }
        }
        let parsed = sigiledit_dicom::parse(source, LoadMode::HeaderFirst);
        match parsed {
            Ok(file) if is_dicomdir(&file) => {
                // A DICOMDIR is an index, not an instance. Reached again, it
                // is not read again.
                self.first_visit(&location);
                if !self.dicomdirs.contains(&canonical) {
                    self.dicomdirs.push(canonical.clone());
                }
                if given {
                    self.dicomdir(&canonical, &file);
                }
            }
            Ok(file) => {
                self.first_visit(&location);
                self.loaded.push(Loaded {
                    location,
                    file,
                    bytes: None,
                    stamp: Some(stamp),
                });
            }
            Err(error) => {
                self.first_visit(&location);
                self.skip(location, error.into());
            }
        }
    }

    /// The files a DICOMDIR at `path` references, in record order.
    fn dicomdir(&mut self, path: &Path, dicomdir: &DicomFile) {
        let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
        for parts in referenced_files(dicomdir) {
            let target = parts
                .iter()
                .fold(folder.clone(), |target, part| target.join(part));
            // A Referenced File ID names a file inside the file-set; one that
            // would leave it is treated as not found.
            let inside = parts.iter().all(|part| is_plain_component(part));
            match self.fs.kind(&target) {
                Ok(EntryKind::File) if inside => self.file(&target, false),
                _ => {
                    let location = Location::Disk(target);
                    if self.first_visit(&location) {
                        self.skip(location, OpenSkipReason::MissingFromDicomdir);
                    }
                }
            }
        }
    }

    /// A zip archive at `path`, read whole into memory.
    fn zip(&mut self, path: &Path, archive: PathBuf) {
        let bytes = match self.fs.read(path) {
            Ok(bytes) => bytes,
            Err(_) => {
                let location = Location::Disk(archive);
                if self.first_visit(&location) {
                    self.skip(location, OpenSkipReason::CouldNotRead);
                }
                return;
            }
        };
        let mut zip = match zip::ZipArchive::new(Cursor::new(bytes)) {
            Ok(zip) => zip,
            Err(_) => {
                let location = Location::Disk(archive);
                if self.first_visit(&location) {
                    self.skip(location, OpenSkipReason::CouldNotReadZip);
                }
                return;
            }
        };
        for index in 0..zip.len() {
            let name = match zip.name_for_index(index) {
                Some(Ok(name)) => name.into_owned(),
                _ => format!("#{}", index + 1),
            };
            let location = Location::ZipEntry {
                archive: archive.clone(),
                entry: name,
            };
            if self.seen.contains(&location) {
                continue;
            }
            let entry = match zip.by_index(index) {
                Ok(entry) if entry.is_dir() => continue,
                Ok(entry) => {
                    let declared = entry.size();
                    entry_bytes(entry, declared, self.zip_entry_cap)
                }
                Err(_) => Err(OpenSkipReason::CouldNotReadZip),
            };
            self.first_visit(&location);
            let bytes = match entry {
                Ok(bytes) => bytes,
                Err(reason) => {
                    self.skip(location, reason);
                    continue;
                }
            };
            match sigiledit_dicom::parse_bytes(&bytes, LoadMode::HeaderFirst) {
                Ok(file) if is_dicomdir(&file) => {}
                Ok(file) => self.loaded.push(Loaded {
                    location,
                    file,
                    bytes: Some(bytes.into()),
                    stamp: None,
                }),
                Err(error) => self.skip(location, error.into()),
            }
        }
    }
}

/// The bytes of one zip entry, whose declared uncompressed size is
/// `declared`, read to at most `cap` bytes. [`OpenSkipReason::TooLargeInZip`]
/// when it declares more than `cap` or inflates past it, and
/// [`OpenSkipReason::CouldNotReadZip`] when it does not read back: a damaged
/// or encrypted entry, or one whose checksum does not match.
fn entry_bytes(entry: impl Read, declared: u64, cap: u64) -> Result<Vec<u8>, OpenSkipReason> {
    if declared > cap {
        return Err(OpenSkipReason::TooLargeInZip);
    }
    let mut bytes = Vec::new();
    // One byte past the cap tells an entry that lies about its size.
    entry
        .take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| OpenSkipReason::CouldNotReadZip)?;
    if bytes.len() as u64 > cap {
        return Err(OpenSkipReason::TooLargeInZip);
    }
    Ok(bytes)
}

/// Whether `source` starts like a zip archive. Leaves it at its start.
fn starts_like_zip(source: &mut Box<dyn Source>) -> io::Result<bool> {
    let mut magic = [0; 4];
    // A file shorter than the magic is not a zip.
    let is_zip = source.read_exact(&mut magic).is_ok() && magic == ZIP_MAGIC;
    source.seek(SeekFrom::Start(0))?;
    Ok(is_zip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use test_corpus::{CorpusFile, DEFAULT_SEED, SessionSpec};

    /// An in-memory file system: files, folders, symbolic links and paths
    /// that fail to read.
    #[derive(Default)]
    struct MemFs {
        files: BTreeMap<PathBuf, Vec<u8>>,
        folders: BTreeSet<PathBuf>,
        /// Link path to the path it points at.
        links: BTreeMap<PathBuf, PathBuf>,
        /// Paths whose reads fail.
        unreadable: BTreeSet<PathBuf>,
    }

    impl MemFs {
        fn with_file(mut self, path: &str, bytes: &[u8]) -> Self {
            let path = PathBuf::from(path);
            let mut parent = path.parent();
            while let Some(folder) = parent {
                self.folders.insert(folder.to_path_buf());
                parent = folder.parent();
            }
            self.files.insert(path, bytes.to_vec());
            self
        }

        fn with_files(self, dir: &str, files: &[CorpusFile]) -> Self {
            files.iter().fold(self, |fs, file| {
                fs.with_file(&format!("{dir}/{}", file.name), &file.bytes)
            })
        }

        fn with_link(mut self, link: &str, target: &str) -> Self {
            self.links
                .insert(PathBuf::from(link), PathBuf::from(target));
            self
        }

        fn with_unreadable(mut self, path: &str) -> Self {
            self.unreadable.insert(PathBuf::from(path));
            self
        }

        fn resolve(&self, path: &Path) -> PathBuf {
            let mut out = PathBuf::new();
            for component in path.components() {
                out.push(component);
                if let Some(target) = self.links.get(&out) {
                    out = target.clone();
                }
            }
            out
        }

        fn check(&self, path: &Path) -> io::Result<PathBuf> {
            let resolved = self.resolve(path);
            if self.unreadable.contains(&resolved) {
                return Err(io::Error::other("unreadable"));
            }
            Ok(resolved)
        }

        fn bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
            let resolved = self.check(path)?;
            self.files
                .get(&resolved)
                .cloned()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        }
    }

    impl FileSource for MemFs {
        fn kind(&self, path: &Path) -> io::Result<EntryKind> {
            let resolved = self.resolve(path);
            if self.folders.contains(&resolved) {
                Ok(EntryKind::Folder)
            } else if self.files.contains_key(&resolved) || self.unreadable.contains(&resolved) {
                Ok(EntryKind::File)
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        }

        fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
            let resolved = self.check(dir)?;
            let names: BTreeSet<_> = self
                .files
                .keys()
                .chain(&self.folders)
                .chain(self.links.keys())
                .filter(|path| path.parent() == Some(resolved.as_path()))
                .filter_map(|path| path.file_name())
                .collect();
            Ok(names.into_iter().map(|name| dir.join(name)).collect())
        }

        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.bytes(path)
        }

        fn open(&self, path: &Path) -> io::Result<Box<dyn Source>> {
            Ok(Box::new(Cursor::new(self.bytes(path)?)))
        }

        fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
            Ok(self.resolve(path))
        }

        fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
            Ok(FileStamp {
                len: self.bytes(path)?.len() as u64,
                modified: None,
            })
        }
    }

    fn corpus() -> test_corpus::Corpus {
        test_corpus::generate(DEFAULT_SEED)
    }

    fn bytes(name: &str) -> Vec<u8> {
        corpus()
            .files
            .into_iter()
            .find(|f| f.name == name)
            .expect("a corpus file")
            .bytes
    }

    fn small() -> Vec<CorpusFile> {
        test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL)
    }

    fn read_paths(fs: &MemFs, paths: &[&str]) -> LoadBatch {
        let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        read(&paths, fs, &HashSet::new())
    }

    /// A location as shown, with `/` for the separator whatever the platform,
    /// so one expected string holds on Windows too: the app itself shows
    /// native separators.
    fn shown(location: &Location) -> String {
        location.to_string().replace('\\', "/")
    }

    fn loaded_names(batch: &LoadBatch) -> Vec<String> {
        batch
            .loaded
            .iter()
            .map(|loaded| shown(&loaded.location))
            .collect()
    }

    fn skipped_names(batch: &LoadBatch) -> Vec<(String, String)> {
        batch
            .skipped
            .iter()
            .map(|s| (shown(&s.location), s.reason.to_string()))
            .collect()
    }

    fn sop_uids(batch: &LoadBatch) -> BTreeSet<String> {
        batch
            .loaded
            .iter()
            .map(|loaded| text(&loaded.file.meta, 0x0002_0003).unwrap())
            .collect()
    }

    fn session_uids(files: &[CorpusFile]) -> BTreeSet<String> {
        files
            .iter()
            .map(|f| {
                let file = sigiledit_dicom::parse_bytes(&f.bytes, LoadMode::HeaderFirst).unwrap();
                text(&file.meta, 0x0002_0003).unwrap()
            })
            .collect()
    }

    #[test]
    fn a_folder_is_read_recursively_in_name_order() {
        let ct = bytes("good/ct-1.dcm");
        let fs = MemFs::default()
            .with_file("/data/b.dcm", &ct)
            .with_file("/data/a/z.dcm", &ct)
            .with_file("/data/a/deeper/y.dcm", &ct)
            .with_file("/data/c/x.dcm", &ct);
        let batch = read_paths(&fs, &["/data"]);
        assert_eq!(
            loaded_names(&batch),
            [
                "/data/a/deeper/y.dcm",
                "/data/a/z.dcm",
                "/data/b.dcm",
                "/data/c/x.dcm"
            ]
        );
        assert!(batch.skipped.is_empty());
        assert!(batch.loaded.iter().all(|l| l.bytes.is_none()));
        assert!(
            batch
                .loaded
                .iter()
                .all(|l| l.file.mode == LoadMode::HeaderFirst)
        );
    }

    // @req-9.1 @unit: reopening a folder after a save in place opens only
    // the originals, not the backups, the exported change log or a leftover
    // temporary file or folder.
    #[test]
    fn a_folder_walk_passes_over_the_backups_and_temporary_files() {
        let ct = bytes("good/ct-1.dcm");
        let fs = MemFs::default()
            .with_file("/data/ct/a.dcm", &ct)
            .with_file("/data/.sigiledit-backups/2026-12-03/ct/a.dcm", &ct)
            .with_file("/data/.sigiledit-backups/2026-12-03/changelog.csv", b"x")
            .with_file("/data/.SIGILEDIT-BACKUPS/b.dcm", &ct)
            .with_file("/data/ct/.a.dcm.sigiledit-tmp", &ct)
            .with_file("/data/.out.sigiledit-tmp/c.dcm", &ct);
        let batch = read_paths(&fs, &["/data"]);
        assert_eq!(loaded_names(&batch), ["/data/ct/a.dcm"]);
        assert!(batch.skipped.is_empty(), "{:?}", skipped_names(&batch));

        // Named directly, a backup folder opens as any other.
        let batch = read_paths(&fs, &["/data/.sigiledit-backups"]);
        assert_eq!(
            loaded_names(&batch),
            ["/data/.sigiledit-backups/2026-12-03/ct/a.dcm"]
        );
    }

    #[test]
    fn a_symbolic_link_loop_ends() {
        let ct = bytes("good/ct-1.dcm");
        let fs = MemFs::default()
            .with_file("/data/sub/1.dcm", &ct)
            .with_link("/data/sub/loop", "/data")
            .with_link("/data/again", "/data/sub");
        let batch = read_paths(&fs, &["/data"]);
        assert_eq!(loaded_names(&batch), ["/data/sub/1.dcm"]);
        assert!(batch.skipped.is_empty());
    }

    #[test]
    fn a_zip_in_a_folder_is_opened_in_memory() {
        let files = small();
        let zip = test_corpus::zip_of(&files);
        let fs = MemFs::default().with_file("/data/patient.ZIP", &zip);
        let batch = read_paths(&fs, &["/data"]);
        assert!(batch.skipped.is_empty(), "{:?}", skipped_names(&batch));
        assert_eq!(sop_uids(&batch), session_uids(&files));
        let first = &batch.loaded[0];
        assert_eq!(
            first.location,
            Location::ZipEntry {
                archive: PathBuf::from("/data/patient.ZIP"),
                entry: files[0].name.clone(),
            }
        );
        assert_eq!(first.bytes.as_deref(), Some(files[0].bytes.as_slice()));
    }

    #[test]
    fn a_zip_given_directly_is_known_by_its_first_bytes() {
        let files = small();
        let fs = MemFs::default().with_file("/data/export", &test_corpus::zip_of(&files));
        let batch = read_paths(&fs, &["/data/export"]);
        assert_eq!(batch.loaded.len(), files.len());

        // Found in a folder, only the name counts.
        let batch = read_paths(&fs, &["/data"]);
        assert!(batch.loaded.is_empty());
        assert_eq!(
            skipped_names(&batch),
            [(
                "/data/export".to_owned(),
                "Not a DICOM Part 10 file".to_owned()
            )]
        );
    }

    #[test]
    fn a_zip_in_a_zip_is_skipped() {
        let files = small();
        let nested = test_corpus::nested_zip(&files[..1], &files[1..2]);
        let fs = MemFs::default().with_file("/data/outer.zip", &nested);
        let batch = read_paths(&fs, &["/data/outer.zip"]);
        assert_eq!(batch.loaded.len(), 1);
        assert_eq!(
            skipped_names(&batch),
            [(
                "/data/outer.zip › inner.zip".to_owned(),
                "Not a DICOM Part 10 file".to_owned()
            )]
        );
    }

    #[test]
    fn a_zip_entry_over_the_cap_is_skipped_as_too_large() {
        let files = small();
        // The cap at the smallest entry: it opens, and every larger one is
        // skipped.
        let cap = files.iter().map(|f| f.bytes.len()).min().unwrap();
        let fs = MemFs::default().with_file("/data/set.zip", &test_corpus::zip_of(&files));
        let paths = [PathBuf::from("/data/set.zip")];
        let batch = read_capped(&paths, &fs, &HashSet::new(), cap as u64);
        let small_enough: Vec<String> = files
            .iter()
            .filter(|f| f.bytes.len() <= cap)
            .map(|f| format!("/data/set.zip › {}", f.name))
            .collect();
        let too_large: Vec<(String, String)> = files
            .iter()
            .filter(|f| f.bytes.len() > cap)
            .map(|f| {
                (
                    format!("/data/set.zip › {}", f.name),
                    "Too large to read from zip archive".to_owned(),
                )
            })
            .collect();
        assert!(!small_enough.is_empty() && !too_large.is_empty());
        assert_eq!(loaded_names(&batch), small_enough);
        assert_eq!(skipped_names(&batch), too_large);
        // At the real cap, all open.
        assert_eq!(
            read_paths(&fs, &["/data/set.zip"]).loaded.len(),
            files.len()
        );
    }

    #[test]
    fn an_entry_that_inflates_past_its_declared_size_stops_at_the_cap() {
        // Declares 10 bytes, gives 100: read to one past the cap, no more.
        let data = vec![7u8; 100];
        assert_eq!(
            entry_bytes(Cursor::new(&data), 10, 50),
            Err(OpenSkipReason::TooLargeInZip)
        );
        assert_eq!(entry_bytes(Cursor::new(&data), 10, 100), Ok(data.clone()));
        assert_eq!(
            entry_bytes(Cursor::new(&data), 101, 100),
            Err(OpenSkipReason::TooLargeInZip)
        );
    }

    #[test]
    fn a_damaged_archive_or_entry_cannot_be_read_from() {
        let fs = MemFs::default().with_file("/data/broken.zip", b"PK\x03\x04 not really a zip");
        let batch = read_paths(&fs, &["/data/broken.zip"]);
        assert_eq!(
            skipped_names(&batch),
            [(
                "/data/broken.zip".to_owned(),
                "Could not read from zip archive".to_owned()
            )]
        );

        // Corrupt the first entry's data: its checksum no longer matches.
        let files = small();
        let mut zip = test_corpus::zip_of(&files[..2]);
        let name_len = u16::from_le_bytes([zip[26], zip[27]]) as usize;
        let extra_len = u16::from_le_bytes([zip[28], zip[29]]) as usize;
        let data = 30 + name_len + extra_len;
        zip[data + 200] ^= 0xFF;
        let fs = MemFs::default().with_file("/data/damaged.zip", &zip);
        let batch = read_paths(&fs, &["/data/damaged.zip"]);
        assert_eq!(batch.loaded.len(), 1);
        assert_eq!(
            skipped_names(&batch),
            [(
                format!("/data/damaged.zip › {}", files[0].name),
                "Could not read from zip archive".to_owned()
            )]
        );
    }

    #[test]
    fn a_dicomdir_given_directly_opens_the_files_it_references() {
        let files = small();
        let dicomdir = test_corpus::dicomdir(&files, &["MISSING/IM9"]);
        let fs = MemFs::default()
            .with_files("/media", &files)
            .with_file("/media/DICOMDIR", &dicomdir.bytes);
        let batch = read_paths(&fs, &["/media/DICOMDIR"]);
        assert_eq!(sop_uids(&batch), session_uids(&files));
        // In record order, which is the generator's.
        let expected: Vec<String> = files.iter().map(|f| format!("/media/{}", f.name)).collect();
        assert_eq!(loaded_names(&batch), expected);
        assert_eq!(
            skipped_names(&batch),
            [(
                "/media/MISSING/IM9".to_owned(),
                "Listed in DICOMDIR but not found".to_owned()
            )]
        );
    }

    #[test]
    fn a_dicomdir_in_a_folder_is_neither_an_instance_nor_counted() {
        let files = small();
        let dicomdir = test_corpus::dicomdir(&files, &["MISSING/IM9"]);
        let fs = MemFs::default()
            .with_files("/media", &files)
            .with_file("/media/DICOMDIR", &dicomdir.bytes);
        let batch = read_paths(&fs, &["/media"]);
        assert_eq!(batch.loaded.len(), files.len());
        assert!(batch.skipped.is_empty());

        let zip = test_corpus::zip_of(&[dicomdir]);
        let fs = MemFs::default().with_file("/media/set.zip", &zip);
        let batch = read_paths(&fs, &["/media/set.zip"]);
        assert!(batch.loaded.is_empty());
        assert!(batch.skipped.is_empty());
    }

    #[test]
    fn a_dicomdir_reference_that_leaves_its_folder_is_not_followed() {
        let files = small();
        let dicomdir = test_corpus::dicomdir(&[], &["..\\outside.dcm"]);
        let fs = MemFs::default()
            .with_file("/outside.dcm", &files[0].bytes)
            .with_file("/media/DICOMDIR", &dicomdir.bytes);
        let batch = read_paths(&fs, &["/media/DICOMDIR"]);
        assert!(batch.loaded.is_empty());
        assert_eq!(batch.skipped.len(), 1);
        assert_eq!(batch.skipped[0].reason, OpenSkipReason::MissingFromDicomdir);
    }

    #[test]
    fn a_file_that_fails_to_read_could_not_be_read() {
        let ct = bytes("good/ct-1.dcm");
        let fs = MemFs::default()
            .with_file("/data/a.dcm", &ct)
            .with_file("/data/b.dcm", &ct)
            .with_unreadable("/data/b.dcm")
            .with_file("/data/c.zip", &test_corpus::zip_of(&small()))
            .with_unreadable("/data/c.zip");
        let batch = read_paths(&fs, &["/data", "/nowhere.dcm"]);
        assert_eq!(loaded_names(&batch), ["/data/a.dcm"]);
        assert_eq!(
            skipped_names(&batch),
            [
                ("/data/b.dcm".to_owned(), "Could not read file".to_owned()),
                ("/data/c.zip".to_owned(), "Could not read file".to_owned()),
                ("/nowhere.dcm".to_owned(), "Could not read file".to_owned()),
            ]
        );
    }

    #[test]
    fn files_that_are_not_part_10_are_skipped_with_the_parsers_reason() {
        let truncated = {
            let ct = bytes("good/ct-1.dcm");
            ct[..ct.len() - 100].to_vec()
        };
        let fs = MemFs::default()
            .with_file("/data/notes.txt", b"not DICOM")
            .with_file("/data/truncated.dcm", &truncated);
        let batch = read_paths(&fs, &["/data/notes.txt", "/data/truncated.dcm"]);
        assert_eq!(
            skipped_names(&batch),
            [
                (
                    "/data/notes.txt".to_owned(),
                    "Not a DICOM Part 10 file".to_owned()
                ),
                (
                    "/data/truncated.dcm".to_owned(),
                    "File ends before its data does".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn a_file_reached_twice_or_already_open_loads_once() {
        let ct = bytes("good/ct-1.dcm");
        let fs = MemFs::default()
            .with_file("/data/a.dcm", &ct)
            .with_file("/data/b.dcm", &ct)
            .with_file("/data/notes.txt", b"text")
            .with_link("/data/link.dcm", "/data/a.dcm");
        let batch = read_paths(
            &fs,
            &["/data", "/data/a.dcm", "/data/link.dcm", "/data/notes.txt"],
        );
        assert_eq!(loaded_names(&batch), ["/data/a.dcm", "/data/b.dcm"]);
        assert_eq!(batch.skipped.len(), 1);

        let open: HashSet<Location> = [Location::Disk(PathBuf::from("/data/a.dcm"))].into();
        let batch = read(&[PathBuf::from("/data")], &fs, &open);
        assert_eq!(loaded_names(&batch), ["/data/b.dcm"]);
    }

    #[test]
    fn the_root_is_the_path_given_or_the_common_folder() {
        let ct = bytes("good/ct-1.dcm");
        let fs = MemFs::default()
            .with_file("/data/p1/a.dcm", &ct)
            .with_file("/data/p1/sub/b.dcm", &ct)
            .with_file("/data/p2/c.dcm", &ct);
        assert_eq!(
            read_paths(&fs, &["/data/p1"]).root,
            PathBuf::from("/data/p1")
        );
        assert_eq!(
            read_paths(&fs, &["/data/p1/a.dcm"]).root,
            PathBuf::from("/data/p1/a.dcm")
        );
        assert_eq!(
            read_paths(&fs, &["/data/p1/a.dcm", "/data/p1/sub/b.dcm"]).root,
            PathBuf::from("/data/p1")
        );
        assert_eq!(
            read_paths(&fs, &["/data/p1/sub", "/data/p2/c.dcm"]).root,
            PathBuf::from("/data")
        );
        assert_eq!(read_paths(&fs, &[]).root, PathBuf::new());
    }

    #[test]
    fn each_reason_has_its_text() {
        let texts: Vec<String> = [
            OpenSkipReason::Parse(SkipReason::NotPart10),
            OpenSkipReason::Parse(SkipReason::NoFileMeta),
            OpenSkipReason::Parse(SkipReason::Truncated),
            OpenSkipReason::CouldNotRead,
            OpenSkipReason::CouldNotReadZip,
            OpenSkipReason::TooLargeInZip,
            OpenSkipReason::MissingFromDicomdir,
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        assert_eq!(
            texts,
            [
                "Not a DICOM Part 10 file",
                "No File Meta Information",
                "File ends before its data does",
                "Could not read file",
                "Could not read from zip archive",
                "Too large to read from zip archive",
                "Listed in DICOMDIR but not found",
            ]
        );
        assert_eq!(
            OpenSkipReason::from(LoadError::Io(io::Error::other("x"))),
            OpenSkipReason::CouldNotRead
        );
        assert_eq!(
            OpenSkipReason::from(LoadError::NotSeekable),
            OpenSkipReason::CouldNotRead
        );
    }

    #[test]
    fn a_disk_file_is_stamped_and_a_zip_entry_is_not() {
        let files = small();
        let fs = MemFs::default()
            .with_file("/data/a.dcm", &files[0].bytes)
            .with_file("/data/set.zip", &test_corpus::zip_of(&files[1..2]));
        let batch = read_paths(&fs, &["/data"]);
        assert_eq!(batch.loaded.len(), 2);
        assert_eq!(
            batch.loaded[0].stamp,
            Some(FileStamp {
                len: files[0].bytes.len() as u64,
                modified: None
            })
        );
        assert_eq!(batch.loaded[1].stamp, None);
    }

    #[test]
    fn a_file_whose_stamp_cannot_be_read_could_not_be_read() {
        /// A file system whose stamps all fail.
        struct NoStamps(MemFs);
        impl FileSource for NoStamps {
            fn kind(&self, path: &Path) -> io::Result<EntryKind> {
                self.0.kind(path)
            }
            fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
                self.0.list(dir)
            }
            fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
                self.0.read(path)
            }
            fn open(&self, path: &Path) -> io::Result<Box<dyn Source>> {
                self.0.open(path)
            }
            fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
                self.0.canonical(path)
            }
            fn stamp(&self, _: &Path) -> io::Result<FileStamp> {
                Err(io::Error::other("no stamp"))
            }
        }
        let fs = NoStamps(MemFs::default().with_file("/data/a.dcm", &bytes("good/ct-1.dcm")));
        let batch = read(&[PathBuf::from("/data")], &fs, &HashSet::new());
        assert!(batch.loaded.is_empty());
        assert_eq!(
            skipped_names(&batch),
            [("/data/a.dcm".to_owned(), "Could not read file".to_owned())]
        );
    }

    #[test]
    fn every_dicomdir_on_disk_is_listed_given_or_found() {
        let files = small();
        let dicomdir = test_corpus::dicomdir(&files, &[]);
        let fs = MemFs::default()
            .with_files("/media", &files)
            .with_file("/media/DICOMDIR", &dicomdir.bytes)
            .with_file("/other/DICOMDIR", &dicomdir.bytes)
            .with_file("/zipped/set.zip", &test_corpus::zip_of(&[dicomdir]));
        let batch = read_paths(&fs, &["/media/DICOMDIR"]);
        assert_eq!(batch.dicomdirs, [PathBuf::from("/media/DICOMDIR")]);
        let batch = read_paths(&fs, &["/media", "/other", "/zipped"]);
        assert_eq!(
            batch.dicomdirs,
            [
                PathBuf::from("/media/DICOMDIR"),
                PathBuf::from("/other/DICOMDIR")
            ]
        );
        let batch = read_paths(&fs, &["/zipped"]);
        assert!(batch.dicomdirs.is_empty());
    }

    #[test]
    fn a_dicomdir_lists_its_referenced_file_ids() {
        let files = small();
        let dicomdir = test_corpus::dicomdir(&files[..2], &[]);
        let file = sigiledit_dicom::parse_bytes(&dicomdir.bytes, LoadMode::HeaderFirst).unwrap();
        assert!(is_dicomdir(&file));
        let expected: Vec<Vec<String>> = files[..2]
            .iter()
            .map(|f| f.name.split('/').map(str::to_owned).collect())
            .collect();
        assert_eq!(referenced_files(&file), expected);
    }
}
