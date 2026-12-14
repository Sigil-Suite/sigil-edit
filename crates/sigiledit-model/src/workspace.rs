// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The workspace: the files open now, in the order they were loaded.
//!
//! Each file is known by its [`Location`]: where it was read from, on disk
//! or inside a zip archive. A location that is already open is never loaded
//! a second time. Two files at different locations are both kept, even when
//! they share a SOP Instance UID (requirement 2.7).
//!
//! An open file changes only through a command ([`crate::commands`]): the
//! workspace keeps the one history of commands, and an untouched copy of
//! every file a command changed, until the history is cleared or
//! discarded. Nothing here writes to disk.
//!
//! Each disk file keeps the [`FileStamp`] it had when it was read, and the
//! workspace keeps every DICOMDIR on disk an open met: what a save checks
//! before it overwrites anything.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use sigiledit_dicom::DicomFile;

use crate::commands::History;
use crate::open::{self, FileSource, FileStamp, LoadBatch, Skipped};
use crate::tags::{PrivateDictionaries, PrivateDictionary};

/// A file's identity in the workspace, given in load order. Never reused
/// while the workspace lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u64);

/// Where a file was read from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Location {
    /// A file on disk, by its canonical path.
    Disk(PathBuf),
    /// An entry of a zip archive, read in memory.
    ZipEntry {
        /// The archive's canonical path.
        archive: PathBuf,
        /// The entry's name in the archive, with `/` separators.
        entry: String,
    },
}

impl Location {
    /// The file's name: the last part of its path or entry name.
    pub fn file_name(&self) -> String {
        match self {
            Location::Disk(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| display_path(path)),
            Location::ZipEntry { entry, .. } => entry
                .rsplit('/')
                .find(|part| !part.is_empty())
                .unwrap_or(entry)
                .to_owned(),
        }
    }

    /// The location written relative to `root`: a disk file under `root`
    /// as its path from there, and a zip entry as its archive's relative
    /// form, then ` › ` and the entry. Anything not under `root` is written
    /// in full, as [`fmt::Display`] does.
    pub fn relative_to(&self, root: &Path) -> String {
        let relative = |path: &Path| match path.strip_prefix(root) {
            Ok(rest) if !rest.as_os_str().is_empty() => display_path(rest),
            Ok(_) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| display_path(path)),
            Err(_) => display_path(path),
        };
        match self {
            Location::Disk(path) => relative(path),
            Location::ZipEntry { archive, entry } => format!("{} › {entry}", relative(archive)),
        }
    }
}

/// A disk file shows its path, and a zip entry `<archive> › <entry>`.
impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Location::Disk(path) => f.write_str(&display_path(path)),
            Location::ZipEntry { archive, entry } => {
                write!(f, "{} › {entry}", display_path(archive))
            }
        }
    }
}

/// `path` as shown to the user: without the `\\?\` prefix that Windows puts
/// on canonical paths.
pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
    }
}

/// One open file.
#[derive(Clone, Debug)]
pub struct OpenFile {
    /// Its identity in the workspace.
    pub id: FileId,
    /// Where it was read from.
    pub location: Location,
    /// The file, parsed header-first.
    pub file: DicomFile,
    /// For a zip entry, its bytes, kept in memory: nothing is extracted to
    /// disk, so they are the only source for its pixels and for writing it
    /// later. Shared, never copied: the pixel load and the save read them
    /// through the same allocation. `None` for a disk file, which is read
    /// again from disk.
    pub bytes: Option<std::sync::Arc<[u8]>>,
    /// A disk file's length and modification time when it was read, or
    /// last saved; `None` for a zip entry.
    pub stamp: Option<FileStamp>,
    /// The workspace's [`Workspace::revision`] when the file was added or
    /// last changed.
    revision: u64,
}

impl OpenFile {
    /// The workspace's [`Workspace::revision`] when the file was added or
    /// last changed: it differs whenever the file's content may differ.
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

/// What one open did, for the status bar and the Files skipped dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenReport {
    /// The files newly loaded into the workspace.
    pub opened: usize,
    /// The files found: those opened and those skipped. Files that were
    /// already open count in neither.
    pub found: usize,
    /// The files not opened, each with its reason, in the order found.
    pub skipped: Vec<Skipped>,
    /// What was opened: the one path given, or the deepest folder common to
    /// several.
    pub root: PathBuf,
}

/// The files open now.
///
/// A clone is a whole copy, pending changes and history included, that
/// changes apart from this one: what a preview such as Regenerate UIDs'
/// *Dry run* applies a command to without staging it here.
#[derive(Clone, Debug, Default)]
pub struct Workspace {
    files: Vec<OpenFile>,
    next_id: u64,
    /// The locations skipped by any open so far that have not loaded
    /// since. A set, so opening a folder twice counts its skipped files
    /// once.
    skipped: BTreeSet<Location>,
    /// The private dictionaries the user loaded this session. Never saved.
    private_dictionaries: PrivateDictionaries,
    /// The commands applied and undone, and the files as they were before
    /// them.
    pub(crate) history: History,
    /// Every DICOMDIR on disk the opens so far met, by canonical path.
    dicomdirs: BTreeSet<PathBuf>,
    /// Rises each time a file is added or may change: see
    /// [`Workspace::revision`].
    revision: u64,
}

impl Workspace {
    /// An empty workspace.
    pub fn new() -> Self {
        Self::default()
    }

    /// The open files, in load order.
    pub fn files(&self) -> &[OpenFile] {
        &self.files
    }

    /// The open file with `id`.
    pub fn get(&self, id: FileId) -> Option<&OpenFile> {
        // Ids are given in load order, so the files are sorted by them.
        self.files
            .binary_search_by_key(&id, |file| file.id)
            .ok()
            .map(|index| &self.files[index])
    }

    /// The open file with `id`, whole, to put a new read of it in place.
    /// Its revision and the workspace's rise.
    pub(crate) fn open_file_mut(&mut self, id: FileId) -> Option<&mut OpenFile> {
        let index = self.files.binary_search_by_key(&id, |file| file.id).ok()?;
        self.revision += 1;
        let open = &mut self.files[index];
        open.revision = self.revision;
        Some(open)
    }

    /// The open file with `id`, to change. Only the command layer changes
    /// a file, so every change is in the history. Its revision and the
    /// workspace's rise.
    pub(crate) fn file_mut(&mut self, id: FileId) -> Option<&mut DicomFile> {
        self.open_file_mut(id).map(|open| &mut open.file)
    }

    /// A number that rises each time a file is added to the workspace or
    /// one of its files may change: a command applied, undone or redone,
    /// discarded, restored, or a file read again. Two equal revisions of
    /// one workspace hold the same files with the same content, so a result
    /// computed from the files can be told apart from a stale one.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The [`OpenFile::revision`] of the open file `id`; `None` when it is
    /// not open.
    pub fn file_revision(&self, id: FileId) -> Option<u64> {
        self.get(id).map(OpenFile::revision)
    }

    /// A copy of the open files as they are now, with the same ids and
    /// revisions, to read on another thread while this workspace goes on
    /// changing. It holds nothing else: no zip entries' bytes, no history,
    /// so no pending changes, no private dictionaries and no skipped files.
    pub fn snapshot(&self) -> Workspace {
        Workspace {
            files: self
                .files
                .iter()
                .map(|open| OpenFile {
                    id: open.id,
                    location: open.location.clone(),
                    file: open.file.clone(),
                    bytes: None,
                    stamp: open.stamp,
                    revision: open.revision,
                })
                .collect(),
            next_id: self.next_id,
            revision: self.revision,
            ..Workspace::default()
        }
    }

    /// Whether a file from `location` is open.
    pub fn contains(&self, location: &Location) -> bool {
        self.files.iter().any(|file| &file.location == location)
    }

    /// How many files the opens so far skipped, each counted once. A file
    /// that loads later is no longer counted.
    pub fn skipped_count(&self) -> usize {
        self.skipped.len()
    }

    /// The locations of every open file.
    pub fn locations(&self) -> HashSet<Location> {
        self.files
            .iter()
            .map(|file| file.location.clone())
            .collect()
    }

    /// Adds the files of `batch`, in order, and reports the open. A file
    /// whose location is already open is passed over and counted nowhere,
    /// so two reads made at the same time never load a file twice.
    pub fn add(&mut self, batch: LoadBatch) -> OpenReport {
        let mut open = self.locations();
        let mut opened = 0;
        self.revision += 1;
        for loaded in batch.loaded {
            if !open.insert(loaded.location.clone()) {
                continue;
            }
            self.skipped.remove(&loaded.location);
            self.files.push(OpenFile {
                id: FileId(self.next_id),
                location: loaded.location,
                file: loaded.file,
                bytes: loaded.bytes,
                stamp: loaded.stamp,
                revision: self.revision,
            });
            self.next_id += 1;
            opened += 1;
        }
        for skipped in &batch.skipped {
            if !open.contains(&skipped.location) {
                self.skipped.insert(skipped.location.clone());
            }
        }
        self.dicomdirs.extend(batch.dicomdirs);
        OpenReport {
            opened,
            found: opened + batch.skipped.len(),
            skipped: batch.skipped,
            root: batch.root,
        }
    }

    /// Every DICOMDIR on disk the opens so far met, given or found in a
    /// folder, by canonical path, in path order.
    pub fn dicomdirs(&self) -> &BTreeSet<PathBuf> {
        &self.dicomdirs
    }

    /// The private dictionaries loaded this session.
    pub fn private_dictionaries(&self) -> &PrivateDictionaries {
        &self.private_dictionaries
    }

    /// Adds a private dictionary for the rest of the session. Its entries
    /// replace any already loaded for the same elements. Nothing is written
    /// to disk.
    pub fn add_private_dictionary(&mut self, dictionary: PrivateDictionary) {
        self.private_dictionaries.add(dictionary);
    }

    /// Closes the open files `ids` (story 1046): they leave the workspace,
    /// with a zip entry's bytes, and so do their pending changes and their
    /// place in the undo and redo history. A command that also changed
    /// files still open keeps its changes to those. Nothing is written to
    /// disk, and the ids are never given again. An id not open is passed
    /// over. The revision rises.
    pub fn close_files(&mut self, ids: &[FileId]) {
        let closed: HashSet<FileId> = ids.iter().copied().collect();
        self.files.retain(|open| !closed.contains(&open.id));
        self.history.forget(&closed);
        self.revision += 1;
    }

    /// Reads `paths` from `fs` and adds what they hold: see [`open::read`]
    /// and [`Workspace::add`].
    pub fn open(&mut self, paths: &[PathBuf], fs: &dyn FileSource) -> OpenReport {
        let batch = open::read(paths, fs, &self.locations());
        self.add(batch)
    }
}

// The model is handed from the thread that reads files to the UI thread.
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<Workspace>();
    assert_send::<OpenFile>();
    assert_send::<OpenReport>();
    assert_send::<LoadBatch>();
    assert_send::<Location>();
    assert_send::<PrivateDictionaries>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open::{Loaded, OpenSkipReason};
    use sigiledit_dicom::{LoadMode, SkipReason, parse_bytes};

    fn corpus_file(name: &str) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus
            .files
            .iter()
            .find(|f| f.name == name)
            .expect("a corpus file");
        parse_bytes(&file.bytes, LoadMode::HeaderFirst).expect("a good file")
    }

    fn disk(path: &str) -> Location {
        Location::Disk(PathBuf::from(path))
    }

    fn loaded(location: Location, file: &DicomFile) -> Loaded {
        Loaded {
            location,
            file: file.clone(),
            bytes: None,
            stamp: None,
        }
    }

    fn batch(loaded: Vec<Loaded>, skipped: Vec<Skipped>) -> LoadBatch {
        LoadBatch {
            loaded,
            skipped,
            root: PathBuf::from("/data"),
            dicomdirs: Vec::new(),
        }
    }

    #[test]
    fn files_get_ids_in_load_order() {
        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = Workspace::new();
        workspace.add(batch(
            vec![loaded(disk("/data/b"), &ct), loaded(disk("/data/a"), &ct)],
            Vec::new(),
        ));
        workspace.add(batch(vec![loaded(disk("/data/c"), &ct)], Vec::new()));
        let order: Vec<_> = workspace
            .files()
            .iter()
            .map(|f| (f.id, f.location.to_string()))
            .collect();
        assert_eq!(
            order,
            [
                (FileId(0), "/data/b".to_owned()),
                (FileId(1), "/data/a".to_owned()),
                (FileId(2), "/data/c".to_owned()),
            ]
        );
        assert_eq!(
            workspace.get(FileId(1)).map(|f| &f.location),
            Some(&disk("/data/a"))
        );
        assert!(workspace.get(FileId(3)).is_none());
    }

    #[test]
    fn add_passes_over_locations_already_open() {
        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = Workspace::new();
        workspace.add(batch(vec![loaded(disk("/data/a"), &ct)], Vec::new()));
        let skipped = Skipped {
            location: disk("/data/notes.txt"),
            reason: OpenSkipReason::Parse(SkipReason::NotPart10),
        };
        let report = workspace.add(batch(
            vec![
                loaded(disk("/data/a"), &ct),
                loaded(disk("/data/b"), &ct),
                loaded(disk("/data/b"), &ct),
            ],
            vec![skipped.clone()],
        ));
        assert_eq!(workspace.files().len(), 2);
        assert_eq!(report.opened, 1);
        assert_eq!(report.found, 2);
        assert_eq!(report.skipped, [skipped]);
        assert_eq!(report.root, PathBuf::from("/data"));
        assert!(workspace.contains(&disk("/data/b")));
        assert!(!workspace.contains(&disk("/data/c")));
        assert_eq!(
            workspace.locations(),
            [disk("/data/a"), disk("/data/b")].into_iter().collect()
        );
    }

    fn skipped(path: &str) -> Skipped {
        Skipped {
            location: disk(path),
            reason: OpenSkipReason::Parse(SkipReason::NotPart10),
        }
    }

    #[test]
    fn skipped_files_are_counted_once_across_opens() {
        let mut workspace = Workspace::new();
        assert_eq!(workspace.skipped_count(), 0);
        workspace.add(batch(
            Vec::new(),
            vec![skipped("/data/a.txt"), skipped("/data/b.txt")],
        ));
        workspace.add(batch(Vec::new(), vec![skipped("/data/a.txt")]));
        assert_eq!(workspace.skipped_count(), 2);
    }

    #[test]
    fn a_skipped_file_that_later_loads_is_no_longer_counted() {
        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = Workspace::new();
        workspace.add(batch(
            Vec::new(),
            vec![skipped("/data/a.dcm"), skipped("/data/b.txt")],
        ));
        workspace.add(batch(vec![loaded(disk("/data/a.dcm"), &ct)], Vec::new()));
        assert_eq!(workspace.skipped_count(), 1);
    }

    #[test]
    fn stamps_and_dicomdirs_are_kept_from_each_open() {
        let ct = corpus_file("good/ct-1.dcm");
        let stamp = FileStamp {
            len: 42,
            modified: None,
        };
        let mut workspace = Workspace::new();
        let mut first = batch(
            vec![Loaded {
                stamp: Some(stamp),
                ..loaded(disk("/data/a"), &ct)
            }],
            Vec::new(),
        );
        first.dicomdirs = vec![PathBuf::from("/data/DICOMDIR")];
        workspace.add(first);
        let mut second = batch(Vec::new(), Vec::new());
        second.dicomdirs = vec![
            PathBuf::from("/media/DICOMDIR"),
            PathBuf::from("/data/DICOMDIR"),
        ];
        workspace.add(second);
        assert_eq!(workspace.files()[0].stamp, Some(stamp));
        assert_eq!(
            workspace.dicomdirs().iter().collect::<Vec<_>>(),
            [Path::new("/data/DICOMDIR"), Path::new("/media/DICOMDIR")]
        );
    }

    #[test]
    fn files_that_share_a_sop_instance_uid_both_load() {
        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = Workspace::new();
        let report = workspace.add(batch(
            vec![
                loaded(disk("/data/original.dcm"), &ct),
                loaded(
                    Location::ZipEntry {
                        archive: PathBuf::from("/data/copy.zip"),
                        entry: "original.dcm".to_owned(),
                    },
                    &ct,
                ),
            ],
            Vec::new(),
        ));
        assert_eq!(report.opened, 2);
        assert_eq!(workspace.files()[0].file, workspace.files()[1].file);
    }

    // @req-13.0 @unit: the revision rises with every change a check must
    // see, and only the files changed get a new one.
    #[test]
    fn the_revision_rises_on_each_add_and_change() {
        use crate::commands::{CommandKind, Edit, Source};
        use sigiledit_dicom::ElementPath;

        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = Workspace::new();
        assert_eq!(workspace.revision(), 0);
        workspace.add(batch(
            vec![loaded(disk("/data/a"), &ct), loaded(disk("/data/b"), &ct)],
            Vec::new(),
        ));
        let added = workspace.revision();
        assert!(added > 0);
        let (a, b) = (FileId(0), FileId(1));
        assert_eq!(workspace.file_revision(a), Some(added));
        assert_eq!(workspace.file_revision(FileId(9)), None);

        let mut last = added;
        let mut rises = |workspace: &Workspace, what: &str| {
            assert!(workspace.revision() > last, "{what}");
            last = workspace.revision();
        };
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    a,
                    ElementPath::top(0x0010_0010),
                    "EDITED^NAME",
                )],
                Source::User,
            )
            .unwrap();
        rises(&workspace, "apply");
        assert_eq!(workspace.file_revision(a), Some(workspace.revision()));
        assert_eq!(workspace.file_revision(b), Some(added), "b is unchanged");
        workspace.undo().unwrap();
        rises(&workspace, "undo");
        workspace.redo().unwrap();
        rises(&workspace, "redo");
        workspace.discard();
        rises(&workspace, "discard");
        workspace.add(batch(vec![loaded(disk("/data/c"), &ct)], Vec::new()));
        rises(&workspace, "add");
    }

    // @req-13.0 @unit: a snapshot holds the same files, ids and revisions,
    // and nothing else.
    #[test]
    fn a_snapshot_holds_the_open_files_as_they_are() {
        let ct = corpus_file("good/ct-1.dcm");
        let mut workspace = Workspace::new();
        workspace.add(batch(
            vec![
                Loaded {
                    bytes: Some(vec![1, 2, 3].into()),
                    ..loaded(disk("/data/a"), &ct)
                },
                loaded(disk("/data/b"), &ct),
            ],
            Vec::new(),
        ));
        let snapshot = workspace.snapshot();
        assert_eq!(snapshot.revision(), workspace.revision());
        assert_eq!(snapshot.files().len(), 2);
        for (copy, open) in snapshot.files().iter().zip(workspace.files()) {
            assert_eq!(copy.id, open.id);
            assert_eq!(copy.location, open.location);
            assert_eq!(copy.file, open.file);
            assert_eq!(copy.revision(), open.revision());
            assert_eq!(copy.bytes, None);
        }
        assert!(snapshot.pending().is_empty());
    }

    #[test]
    fn a_disk_location_shows_its_path_and_a_zip_entry_its_archive_and_name() {
        assert_eq!(disk("/data/ct/1.dcm").to_string(), "/data/ct/1.dcm");
        let entry = Location::ZipEntry {
            archive: PathBuf::from("/data/plan.zip"),
            entry: "rt/plan.dcm".to_owned(),
        };
        assert_eq!(entry.to_string(), "/data/plan.zip › rt/plan.dcm");
        assert_eq!(entry.file_name(), "plan.dcm");
        assert_eq!(disk("/data/ct/1.dcm").file_name(), "1.dcm");
    }

    #[test]
    fn a_location_is_written_relative_to_the_root_it_is_under() {
        let root = Path::new("/data");
        assert_eq!(disk("/data/ct/1.dcm").relative_to(root), "ct/1.dcm");
        assert_eq!(disk("/data").relative_to(root), "data");
        assert_eq!(disk("/other/1.dcm").relative_to(root), "/other/1.dcm");
        let entry = Location::ZipEntry {
            archive: PathBuf::from("/data/plan.zip"),
            entry: "rt/plan.dcm".to_owned(),
        };
        assert_eq!(entry.relative_to(root), "plan.zip › rt/plan.dcm");
        assert_eq!(
            entry.relative_to(Path::new("/data/plan.zip")),
            "plan.zip › rt/plan.dcm"
        );
    }

    #[test]
    fn windows_verbatim_prefixes_are_not_shown() {
        assert_eq!(
            display_path(Path::new(r"\\?\C:\DICOM\1.dcm")),
            r"C:\DICOM\1.dcm"
        );
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\share\1.dcm")),
            r"\\server\share\1.dcm"
        );
        assert_eq!(display_path(Path::new("/data/1.dcm")), "/data/1.dcm");
    }
}
