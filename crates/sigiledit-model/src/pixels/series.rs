// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Loading one series' pixels, on demand (requirement 2.3).
//!
//! [`SeriesLoad::new`] takes what it needs of the series' files from the
//! workspace, reading nothing, so the load can then run apart from it: on
//! a thread of its own on the desktop, or a file at a time between the web
//! build's events. Each [`SeriesLoad::step`] reads one file's Pixel Data
//! again from its source, through the same [`FileSource`] it was opened
//! with (a zip entry from its bytes in memory), and decodes every frame,
//! reporting each. Only the files given are read.
//!
//! A failure in any file or frame fails the whole series, with a message
//! naming the file and frame ([`SeriesError`]); nothing panics.

use std::fmt;
use std::io::Cursor;
use std::sync::Arc;

use sigiledit_dicom::{LoadError, PixelDataInfo, SkipReason, read_pixel_data};

use super::Frame;
use super::codec::{Codec, codec_for};
use super::error::PixelError;
use super::frames::{EncapsulatedFrames, PixelParams, decode_frame, native_frame};
use crate::open::{FileSource, FileStamp};
use crate::workspace::{FileId, Location, Workspace};

/// (7FE0,0010) Pixel Data; the float forms have no decoder.
const PIXEL_DATA: u32 = 0x7FE0_0010;

/// One file's decoded frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePixels {
    /// The file.
    pub id: FileId,
    /// What its header says of its pixels.
    pub params: PixelParams,
    /// Its frames, in order.
    pub frames: Vec<Frame>,
}

/// A series' decoded frames, file by file in the order given. Decoded for
/// display only: nothing here is ever written back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesPixels {
    /// The files, in order.
    pub files: Vec<FilePixels>,
}

impl SeriesPixels {
    /// Every frame of every file, in order.
    pub fn frames(&self) -> impl Iterator<Item = &Frame> {
        self.files.iter().flat_map(|file| &file.frames)
    }

    /// How many frames there are in all.
    pub fn frame_count(&self) -> usize {
        self.files.iter().map(|file| file.frames.len()).sum()
    }
}

/// Why a series' pixels could not be loaded: the file and frame, and what
/// went wrong there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesError {
    /// The file's name.
    pub file: String,
    /// The frame, counted from 1, when it went wrong in one.
    pub frame: Option<usize>,
    /// What went wrong.
    pub error: PixelError,
}

impl fmt::Display for SeriesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Pixels can't be shown: {} ({}",
            self.error.reason(),
            self.file
        )?;
        if let Some(frame) = self.frame {
            write!(f, ", frame {frame}")?;
        }
        f.write_str("). Tags stay editable.")
    }
}

impl std::error::Error for SeriesError {}

/// What loading one file needs, copied from the workspace.
#[derive(Clone, Debug)]
struct Job {
    id: FileId,
    name: String,
    location: Location,
    /// A zip entry's bytes, shared with the workspace, never copied;
    /// `None` for a disk file.
    bytes: Option<Arc<[u8]>>,
    /// The disk file's stamp when it was opened.
    stamp: Option<FileStamp>,
    pixel_data: Option<PixelDataInfo>,
    /// The codec and parameters, or why there are none.
    header: Result<(Codec, PixelParams), PixelError>,
}

/// A series' pixels being loaded, one file per [`SeriesLoad::step`].
#[derive(Clone, Debug)]
pub struct SeriesLoad {
    jobs: Vec<Job>,
    next: usize,
    done_frames: usize,
    total_frames: usize,
    loaded: Vec<FilePixels>,
}

impl SeriesLoad {
    /// A load of the files `ids` of `workspace`, in that order; ids not
    /// open are left out. Reads nothing, and copies no file's bytes: a zip
    /// entry's are shared with the workspace.
    pub fn new(workspace: &Workspace, ids: &[FileId]) -> Self {
        let jobs: Vec<Job> = ids
            .iter()
            .filter_map(|&id| workspace.get(id))
            .map(|open| Job {
                id: open.id,
                name: open.location.file_name(),
                location: open.location.clone(),
                bytes: open.bytes.clone(),
                stamp: open.stamp,
                pixel_data: open.file.pixel_data.clone(),
                header: codec_for(&open.file.transfer_syntax.uid)
                    .and_then(|codec| Ok((codec, PixelParams::from_file(&open.file)?))),
            })
            .collect();
        let total_frames = jobs
            .iter()
            .map(|job| job.header.as_ref().map_or(1, |(_, p)| p.frames))
            .sum();
        SeriesLoad {
            jobs,
            next: 0,
            done_frames: 0,
            total_frames,
            loaded: Vec::new(),
        }
    }

    /// How many frames the series has, by its headers.
    pub fn total_frames(&self) -> usize {
        self.total_frames
    }

    /// How many have been decoded.
    pub fn done_frames(&self) -> usize {
        self.done_frames
    }

    /// The files the load reads, in order.
    pub fn files(&self) -> Vec<FileId> {
        self.jobs.iter().map(|job| job.id).collect()
    }

    /// Loads the next file from `source`, calling `progress` with the
    /// frames done and the total after each frame. Gives the series' pixels
    /// once the last file is loaded, `None` before.
    pub fn step(
        &mut self,
        source: &dyn FileSource,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Option<SeriesPixels>, SeriesError> {
        if let Some(job) = self.jobs.get(self.next) {
            let frames = self.load(job, source, progress)?;
            self.done_frames += frames.len();
            if let Ok((_, params)) = &job.header {
                self.loaded.push(FilePixels {
                    id: job.id,
                    params: params.clone(),
                    frames,
                });
            }
            self.next += 1;
        }
        if self.next < self.jobs.len() {
            return Ok(None);
        }
        Ok(Some(SeriesPixels {
            files: std::mem::take(&mut self.loaded),
        }))
    }

    /// Loads every file left, in order.
    pub fn run(
        self,
        source: &dyn FileSource,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<SeriesPixels, SeriesError> {
        let pixels = self.run_while(source, progress, &|| true)?;
        Ok(pixels.unwrap_or_default())
    }

    /// Loads every file left, in order, while `wanted` says the load is
    /// still wanted, asking it before each file. `None` when it stopped
    /// early: a later choice replaced it, and no more files are read.
    pub fn run_while(
        mut self,
        source: &dyn FileSource,
        progress: &mut dyn FnMut(usize, usize),
        wanted: &dyn Fn() -> bool,
    ) -> Result<Option<SeriesPixels>, SeriesError> {
        loop {
            if !wanted() {
                return Ok(None);
            }
            if let Some(pixels) = self.step(source, progress)? {
                return Ok(Some(pixels));
            }
        }
    }

    fn load(
        &self,
        job: &Job,
        source: &dyn FileSource,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<Frame>, SeriesError> {
        let fail = |frame: Option<usize>, error: PixelError| SeriesError {
            file: job.name.clone(),
            frame,
            error,
        };
        let (codec, params) = job.header.clone().map_err(|error| fail(None, error))?;
        let info = job.pixel_data.as_ref().ok_or_else(|| {
            fail(
                None,
                PixelError::MissingAttribute("Pixel Data (7FE0,0010)".into()),
            )
        })?;
        if info.tag != PIXEL_DATA {
            return Err(fail(
                None,
                PixelError::UnsupportedEncoding("float pixel data".to_owned()),
            ));
        }
        let encapsulated = codec != Codec::Native;
        if info.encapsulated != encapsulated {
            return Err(fail(
                None,
                PixelError::corrupt(if encapsulated {
                    "native pixel data in a compressed transfer syntax"
                } else {
                    "compressed pixel data in a native transfer syntax"
                }),
            ));
        }
        let value = read_value(job, info, source).map_err(|error| fail(None, error))?;
        let mut frames = Vec::with_capacity(params.frames.min(4096));
        let mut done = self.done_frames;
        let mut report = |done: &mut usize| {
            *done += 1;
            progress(*done, self.total_frames);
        };
        if encapsulated {
            let split = EncapsulatedFrames::parse(&value, params.frames, codec)
                .map_err(|error| fail(None, error))?;
            for index in 0..split.len() {
                let bytes = split
                    .frame(index)
                    .ok_or_else(|| fail(Some(index + 1), PixelError::Truncated))?;
                let frame = decode_frame(codec, &params, &bytes)
                    .map_err(|error| fail(Some(index + 1), error))?;
                frames.push(frame);
                report(&mut done);
            }
        } else {
            for index in 0..params.frames {
                let frame = native_frame(&params, &value, index)
                    .map_err(|error| fail(Some(index + 1), error))?;
                frames.push(frame);
                report(&mut done);
            }
        }
        Ok(frames)
    }
}

/// The raw Pixel Data value of `job`, from its source.
fn read_value(
    job: &Job,
    info: &PixelDataInfo,
    source: &dyn FileSource,
) -> Result<Vec<u8>, PixelError> {
    let read = match (&job.location, &job.bytes) {
        (_, Some(bytes)) => read_pixel_data(Cursor::new(&bytes[..]), info),
        (Location::Disk(path), None) => {
            let stamp = source
                .stamp(path)
                .map_err(|error| PixelError::Unreadable(error.to_string()))?;
            if job.stamp.is_some_and(|opened| opened != stamp) {
                return Err(PixelError::Unreadable(
                    "the file changed on disk since it was opened".to_owned(),
                ));
            }
            let reader = source
                .open(path)
                .map_err(|error| PixelError::Unreadable(error.to_string()))?;
            read_pixel_data(reader, info)
        }
        (Location::ZipEntry { .. }, None) => {
            return Err(PixelError::Unreadable(
                "the zip entry's bytes are no longer in memory".to_owned(),
            ));
        }
    };
    read.map_err(|error| match error {
        LoadError::NotSeekable => {
            PixelError::Unreadable("a deflated file's pixel data can't be read on its own".into())
        }
        LoadError::Skip(SkipReason::Truncated) => PixelError::Truncated,
        other => PixelError::Unreadable(other.to_string()),
    })
}

/// Loads the pixels of the files `ids` of `workspace` from `source` at
/// once: [`SeriesLoad::run`].
pub fn load_series(
    workspace: &Workspace,
    ids: &[FileId],
    source: &dyn FileSource,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<SeriesPixels, SeriesError> {
    SeriesLoad::new(workspace, ids).run(source, progress)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use test_corpus::codecs::{FrameLayout, codec_image, fixture};
    use test_corpus::{CorpusFile, DEFAULT_SEED};

    use super::*;
    use crate::open::{EntryKind, Source};

    /// Files in memory, under `/s`, recording each one opened for reading
    /// after the open.
    #[derive(Default)]
    struct Mem {
        files: BTreeMap<PathBuf, Vec<u8>>,
        opened: Mutex<Vec<PathBuf>>,
    }

    impl Mem {
        fn of(files: &[CorpusFile]) -> Self {
            let mut mem = Mem::default();
            for file in files {
                mem.files
                    .insert(Path::new("/s").join(&file.name), file.bytes.clone());
            }
            mem
        }

        fn opened_names(&self) -> Vec<String> {
            self.opened
                .lock()
                .unwrap()
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        }

        fn bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }
    }

    impl FileSource for Mem {
        fn kind(&self, path: &Path) -> io::Result<EntryKind> {
            if self.files.contains_key(path) {
                Ok(EntryKind::File)
            } else if self.files.keys().any(|p| p.starts_with(path)) {
                Ok(EntryKind::Folder)
            } else {
                Err(io::ErrorKind::NotFound.into())
            }
        }

        fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
            let mut out: Vec<PathBuf> = self
                .files
                .keys()
                .filter_map(|p| p.strip_prefix(dir).ok())
                .filter_map(|rest| rest.components().next())
                .map(|first| dir.join(first))
                .collect();
            out.dedup();
            Ok(out)
        }

        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.bytes(path)
        }

        fn open(&self, path: &Path) -> io::Result<Box<dyn Source>> {
            self.opened.lock().unwrap().push(path.to_path_buf());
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

    /// `files` opened from `/s`, with the source, which has recorded
    /// nothing yet.
    fn opened(files: &[CorpusFile]) -> (Workspace, Mem) {
        let mem = Mem::of(files);
        let mut workspace = Workspace::default();
        let report = workspace.open(&[PathBuf::from("/s")], &mem);
        assert_eq!(report.opened, files.len(), "{report:?}");
        mem.opened.lock().unwrap().clear();
        (workspace, mem)
    }

    fn id_of(workspace: &Workspace, name: &str) -> FileId {
        workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == name)
            .unwrap()
            .id
    }

    #[test]
    fn only_the_files_given_are_read_with_progress_per_frame() {
        let files = vec![
            codec_image(fixture("rle-16"), 2, FrameLayout::OffsetTable),
            codec_image(fixture("ls-12"), 1, FrameLayout::OffsetTable),
            codec_image(fixture("j2k-16"), 3, FrameLayout::EmptyTable),
        ];
        let (workspace, mem) = opened(&files);
        let ids = [
            id_of(&workspace, "j2k-16.dcm"),
            id_of(&workspace, "rle-16.dcm"),
        ];
        let load = SeriesLoad::new(&workspace, &ids);
        assert!(mem.opened_names().is_empty(), "making a load reads nothing");
        assert_eq!(load.total_frames(), 5);
        let mut seen = Vec::new();
        let pixels = load
            .run(&mem, &mut |done, total| seen.push((done, total)))
            .unwrap();
        assert_eq!(mem.opened_names(), ["j2k-16.dcm", "rle-16.dcm"]);
        assert_eq!(seen, [(1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]);
        assert_eq!(pixels.frame_count(), 5);
        assert_eq!(pixels.files[0].id, ids[0]);
        for frame in pixels.frames() {
            assert_eq!(frame.values.len(), 24 * 16);
        }
        assert_eq!(
            pixels.files[1].frames[1].values.to_i64(),
            fixture("rle-16").reference_i64()
        );
    }

    // Each frame of a multi-frame object, whatever its fragments, decodes
    // on its own to the reference.
    #[test]
    fn every_layout_of_a_multi_frame_object_gives_each_frame() {
        for layout in [
            FrameLayout::OffsetTable,
            FrameLayout::EmptyTable,
            FrameLayout::Fragmented { table: true },
            FrameLayout::Fragmented { table: false },
        ] {
            for name in ["j2k-16", "ls-12", "lossless-16", "baseline-gray"] {
                let fixture = fixture(name);
                let (workspace, mem) = opened(&[codec_image(fixture, 3, layout)]);
                let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
                let pixels = load_series(&workspace, &ids, &mem, &mut |_, _| {})
                    .unwrap_or_else(|e| panic!("{name} {layout:?}: {e}"));
                assert_eq!(pixels.frame_count(), 3, "{name} {layout:?}");
                for frame in pixels.frames() {
                    let d = fixture.largest_difference(&frame.values.to_i64());
                    assert!(
                        d.is_some_and(|d| d <= fixture.tolerance),
                        "{name} {layout:?}"
                    );
                }
            }
        }
    }

    // A load a later choice replaced stops between files: the files after
    // it are never read.
    #[test]
    fn a_load_no_longer_wanted_stops_between_files() {
        let files = vec![
            codec_image(fixture("rle-16"), 2, FrameLayout::OffsetTable),
            codec_image(fixture("ls-12"), 1, FrameLayout::OffsetTable),
            codec_image(fixture("j2k-16"), 3, FrameLayout::EmptyTable),
        ];
        let (workspace, mem) = opened(&files);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let replaced = std::cell::Cell::new(false);
        let result = SeriesLoad::new(&workspace, &ids)
            .run_while(
                &mem,
                &mut |done, _| {
                    // Replaced while its first file decodes.
                    if done == 1 {
                        replaced.set(true);
                    }
                },
                &|| !replaced.get(),
            )
            .unwrap();
        assert_eq!(result, None);
        assert_eq!(mem.opened_names().len(), 1, "{:?}", mem.opened_names());
        // Never wanted: nothing is read.
        mem.opened.lock().unwrap().clear();
        let none = SeriesLoad::new(&workspace, &ids)
            .run_while(&mem, &mut |_, _| {}, &|| false)
            .unwrap();
        assert_eq!(none, None);
        assert!(mem.opened_names().is_empty());
    }

    #[test]
    fn a_zip_entrys_bytes_are_shared_not_copied() {
        let inner = [codec_image(fixture("rle-16"), 1, FrameLayout::OffsetTable)];
        let zip = CorpusFile {
            name: "a.zip".into(),
            bytes: test_corpus::zip_of(&inner),
        };
        let (workspace, _) = opened(&[zip]);
        let open = &workspace.files()[0];
        let load = SeriesLoad::new(&workspace, &[open.id]);
        let shared = load.jobs[0].bytes.as_ref().unwrap();
        assert!(Arc::ptr_eq(shared, open.bytes.as_ref().unwrap()));
    }

    #[test]
    fn native_series_load_frame_by_frame() {
        let corpus = test_corpus::generate(DEFAULT_SEED);
        let files: Vec<CorpusFile> = corpus
            .files
            .into_iter()
            .filter(|f| {
                ["good/ct-1.dcm", "good/pet-1.dcm", "good/rtdose.dcm"].contains(&f.name.as_str())
            })
            .collect();
        let (workspace, mem) = opened(&files);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let pixels = load_series(&workspace, &ids, &mem, &mut |_, _| {}).unwrap();
        // One CT and one PET slice, and two dose frames.
        assert_eq!(pixels.frame_count(), 4);
    }

    // @req-8.3: a transfer syntax with no decoder names it, and the file.
    #[test]
    fn a_transfer_syntax_with_no_decoder_fails_naming_it() {
        let mut jxl = *fixture("j2k-16");
        jxl.transfer_syntax = "1.2.840.10008.1.2.4.112";
        let (workspace, mem) = opened(&[codec_image(&jxl, 1, FrameLayout::OffsetTable)]);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let error = load_series(&workspace, &ids, &mem, &mut |_, _| {}).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Pixels can't be shown: transfer syntax JPEG XL (1.2.840.10008.1.2.4.112) has no \
             decoder (j2k-16.dcm). Tags stay editable."
        );
        assert!(mem.opened_names().is_empty(), "nothing is read for it");
    }

    #[test]
    fn a_corrupt_frame_fails_the_whole_series_naming_file_and_frame() {
        let mut broken = *fixture("ls-12");
        let mut bytes = broken.bytes.to_vec();
        let middle = bytes.len() / 2;
        bytes.drain(middle..middle + 40);
        broken.bytes = Box::leak(bytes.into_boxed_slice());
        let good = codec_image(fixture("rle-16"), 1, FrameLayout::OffsetTable);
        let mut bad = codec_image(&broken, 2, FrameLayout::OffsetTable);
        bad.name = "codecs/zz-broken.dcm".to_owned();
        let (workspace, mem) = opened(&[good, bad]);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let error = load_series(&workspace, &ids, &mem, &mut |_, _| {}).unwrap_err();
        assert_eq!(error.file, "zz-broken.dcm");
        assert_eq!(error.frame, Some(1));
        assert!(
            error.to_string().contains("(zz-broken.dcm, frame 1)"),
            "{error}"
        );
    }

    #[test]
    fn a_file_changed_on_disk_or_gone_is_unreadable() {
        let (workspace, mut mem) =
            opened(&[codec_image(fixture("rle-16"), 1, FrameLayout::OffsetTable)]);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let path = mem.files.keys().next().unwrap().clone();
        mem.files.get_mut(&path).unwrap().push(0);
        let error = load_series(&workspace, &ids, &mem, &mut |_, _| {}).unwrap_err();
        assert!(matches!(error.error, PixelError::Unreadable(_)), "{error}");
        mem.files.clear();
        let error = load_series(&workspace, &ids, &mem, &mut |_, _| {}).unwrap_err();
        assert!(matches!(error.error, PixelError::Unreadable(_)), "{error}");
    }

    #[test]
    fn a_deflated_file_or_one_with_no_pixel_data_says_so() {
        let file = codec_image(fixture("rle-16"), 1, FrameLayout::OffsetTable);
        let (workspace, mem) = opened(&[file]);
        let open = &workspace.files()[0];
        let mut info = open.file.pixel_data.clone().unwrap();
        info.offset = None;
        let job = Job {
            id: open.id,
            name: "x.dcm".into(),
            location: open.location.clone(),
            bytes: None,
            stamp: None,
            pixel_data: Some(info.clone()),
            header: Err(PixelError::Truncated),
        };
        assert!(matches!(
            read_value(&job, &info, &mem),
            Err(PixelError::Unreadable(why)) if why.contains("deflated")
        ));
        let corpus = test_corpus::generate(DEFAULT_SEED);
        let reg: Vec<CorpusFile> = corpus
            .files
            .into_iter()
            .filter(|f| f.name == "good/reg.dcm")
            .collect();
        let (workspace, mem) = opened(&reg);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let error = load_series(&workspace, &ids, &mem, &mut |_, _| {}).unwrap_err();
        assert!(
            matches!(error.error, PixelError::MissingAttribute(_)),
            "{error}"
        );
    }

    #[test]
    fn a_zip_entry_loads_from_its_bytes_in_memory() {
        let inner = [codec_image(fixture("rle-rgb"), 1, FrameLayout::OffsetTable)];
        let zip = CorpusFile {
            name: "a.zip".into(),
            bytes: test_corpus::zip_of(&inner),
        };
        let (workspace, mem) = opened(&[zip]);
        let ids: Vec<FileId> = workspace.files().iter().map(|f| f.id).collect();
        let pixels = load_series(&workspace, &ids, &mem, &mut |_, _| {}).unwrap();
        assert!(
            mem.opened_names().is_empty(),
            "the archive is not read again"
        );
        assert_eq!(
            pixels.files[0].frames[0].values.to_i64(),
            fixture("rle-rgb").reference_i64()
        );
    }
}
