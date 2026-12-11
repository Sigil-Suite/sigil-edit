// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 2.3 and 8.3, on real folders:
//! opening reads no pixel data, loading a series reads only its pixels,
//! and each codec's image decodes to its reference while its file stays
//! as it was.

use std::collections::BTreeMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sigiledit_model::open::{EntryKind, Source};
use sigiledit_model::pixels::load_series;
use sigiledit_model::{FileId, FileSource, FileStamp, StdFs, Workspace, build_tree};
use test_corpus::codecs::{FIXTURES, FrameLayout, codec_image};
use test_corpus::{DEFAULT_SEED, SessionSpec, session, write_files};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-pixels-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The real disk, recording the furthest byte read of each file, with no
/// read-ahead buffer, so what is recorded is what the reader asked for.
#[derive(Clone, Default)]
struct Counting(Arc<Mutex<BTreeMap<PathBuf, u64>>>);

struct CountingFile {
    file: std::fs::File,
    path: PathBuf,
    furthest: Arc<Mutex<BTreeMap<PathBuf, u64>>>,
}

impl Read for CountingFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        let end = self.file.stream_position()?;
        let mut furthest = self.furthest.lock().unwrap();
        let seen = furthest.entry(self.path.clone()).or_default();
        *seen = (*seen).max(end);
        Ok(n)
    }
}

impl Seek for CountingFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

impl FileSource for Counting {
    fn kind(&self, path: &Path) -> io::Result<EntryKind> {
        StdFs.kind(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        StdFs.list(dir)
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let bytes = StdFs.read(path)?;
        self.0
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), bytes.len() as u64);
        Ok(bytes)
    }
    fn open(&self, path: &Path) -> io::Result<Box<dyn Source>> {
        Ok(Box::new(CountingFile {
            file: std::fs::File::open(path)?,
            path: path.to_path_buf(),
            furthest: self.0.clone(),
        }))
    }
    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        StdFs.canonical(path)
    }
    fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
        StdFs.stamp(path)
    }
}

/// The files of each series of `workspace`, by modality, in order.
fn series_files(workspace: &Workspace) -> Vec<(String, Vec<FileId>)> {
    build_tree(workspace)
        .series()
        .map(|s| {
            (
                s.modality.clone(),
                s.instances.iter().map(|i| i.id).collect(),
            )
        })
        .collect()
}

// @req-2.3: Headers load first and pixels only on demand.
#[test]
fn opening_a_200_slice_ct_reads_no_pixels_and_loading_reads_only_its_series() {
    let dir = TempDir::new("header-first");
    let spec = SessionSpec {
        ct_slices: 200,
        cbct_series: 1,
        cbct_slices: 3,
        rtstructs: 0,
        rtplans: 0,
        rtdoses: 0,
        image_size: 16,
    };
    write_files(session(DEFAULT_SEED, &spec), &dir.0).unwrap();
    let disk = Counting::default();
    let mut workspace = Workspace::default();
    let report = workspace.open(std::slice::from_ref(&dir.0), &disk);
    assert_eq!(report.opened, 203);

    // Every header is parsed and no Pixel Data byte has been read.
    let offset_of = |id: FileId| {
        let open = workspace.get(id).unwrap();
        open.file.pixel_data.as_ref().unwrap().offset.unwrap()
    };
    let path_of = |id: FileId| match &workspace.get(id).unwrap().location {
        sigiledit_model::Location::Disk(path) => path.clone(),
        other => panic!("{other:?}"),
    };
    {
        let furthest = disk.0.lock().unwrap();
        assert_eq!(furthest.len(), 203, "every file was opened");
        for file in workspace.files() {
            let read = furthest[&path_of(file.id)];
            assert!(
                read <= offset_of(file.id),
                "{}: read to {read}, pixels at {}",
                file.location,
                offset_of(file.id)
            );
        }
    }

    // Opening the series in the graphics view loads its pixels.
    let series = series_files(&workspace);
    let (ct, cbct): (Vec<_>, Vec<_>) = series.into_iter().partition(|(_, ids)| ids.len() == 200);
    let (ct, cbct) = (&ct[0].1, &cbct[0].1);
    disk.0.lock().unwrap().clear();
    let pixels = load_series(&workspace, ct, &disk, &mut |_, _| {}).unwrap();
    assert_eq!(pixels.frame_count(), 200);
    let furthest = disk.0.lock().unwrap();
    assert_eq!(furthest.len(), 200, "only the chosen series is read");
    for &id in ct {
        assert!(
            furthest[&path_of(id)] > offset_of(id),
            "its pixels are read"
        );
    }
    for &id in cbct {
        assert!(
            !furthest.contains_key(&path_of(id)),
            "the other series stays unread"
        );
    }
}

// @req-8.3: Compressed images are decoded for display only.
#[test]
fn each_codec_decodes_to_its_reference_and_its_file_is_untouched() {
    let dir = TempDir::new("codecs");
    let files: Vec<_> = FIXTURES
        .iter()
        .map(|f| codec_image(f, 2, FrameLayout::OffsetTable))
        .collect();
    write_files(files.clone(), &dir.0).unwrap();
    let mut workspace = Workspace::default();
    workspace.open(std::slice::from_ref(&dir.0), &StdFs);
    for (fixture, file) in FIXTURES.iter().zip(&files) {
        let open = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == format!("{}.dcm", fixture.name))
            .unwrap();
        let pixels = load_series(&workspace, &[open.id], &StdFs, &mut |_, _| {})
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
        assert_eq!(pixels.frame_count(), 2);
        for frame in pixels.frames() {
            assert_eq!(
                frame.photometric, fixture.decoded_photometric,
                "{}",
                fixture.name
            );
            let difference = fixture.largest_difference(&frame.values.to_i64());
            assert!(
                difference.is_some_and(|d| d <= fixture.tolerance),
                "{} ({}): {difference:?}",
                fixture.name,
                fixture.codec
            );
        }
        let on_disk = std::fs::read(
            file.name
                .split('/')
                .fold(dir.0.clone(), |p, part| p.join(part)),
        )
        .unwrap();
        assert_eq!(on_disk, file.bytes, "{} is untouched", fixture.name);
        assert!(workspace.pending().is_empty());
    }
}
