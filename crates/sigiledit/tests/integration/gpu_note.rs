// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of the Windows build's note of whether a GPU offered
//! Direct3D 12 (story 892, review of PR 449), on a temporary folder: what
//! one start keeps is what the next reads, and the look taken after the
//! window shows keeps its answer.

use std::path::PathBuf;
use std::time::Duration;

use sigiledit::windows_renderer::{GpuNote, NoteState};

/// A folder of its own for `test`, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-gpu-note-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        TempDir(dir)
    }

    /// The note in a folder not made yet, as on a first start.
    fn note(&self) -> GpuNote {
        GpuNote::at(self.0.join("SigilEdit").join(GpuNote::FILE_NAME))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_one_start_keeps_the_next_reads() {
    let dir = TempDir::new("keep");
    let note = dir.note();
    assert_eq!(note.read(), None, "nothing kept before the first start");
    for state in [
        NoteState::NoGpu,
        NoteState::TryingSkia {
            since: 1_800_000_000,
        },
        NoteState::Gpu,
        NoteState::SkiaFailed { at: 1_800_000_000 },
    ] {
        note.write(state).expect("kept");
        assert_eq!(note.read(), Some(state));
    }
}

#[test]
fn a_note_that_holds_no_answer_is_not_known() {
    let dir = TempDir::new("garbled");
    let note = dir.note();
    note.write(NoteState::Gpu).expect("kept");
    std::fs::write(dir.0.join("SigilEdit").join(GpuNote::FILE_NAME), "maybe").unwrap();
    assert_eq!(note.read(), None);
}

#[test]
fn the_look_after_the_window_shows_keeps_its_answer_for_the_next_start() {
    let dir = TempDir::new("refresh");
    dir.note().write(NoteState::Gpu).expect("kept");
    assert_eq!(dir.note().looked(), None);
    dir.note()
        .refresh_later(Duration::ZERO, || 1_800_000_000, || false)
        .wait();
    assert_eq!(dir.note().read(), Some(NoteState::NoGpu), "no GPU now");
    assert_eq!(
        dir.note().looked(),
        Some(1_800_000_000),
        "and when it looked"
    );
}

// Second review of PR 449: a look that finds a GPU does not undo a Skia
// that failed to start, so the next start does not try it again.
#[test]
fn the_look_leaves_a_failed_skia_alone() {
    let dir = TempDir::new("failed");
    dir.note()
        .write(NoteState::SkiaFailed { at: 1_800_000_000 })
        .expect("kept");
    dir.note()
        .refresh_later(Duration::ZERO, || 1_800_000_000, || true)
        .wait();
    assert_eq!(
        dir.note().read(),
        Some(NoteState::SkiaFailed { at: 1_800_000_000 })
    );
}

// Third review of PR 449: a look that finds a Skia trial kept leaves it,
// and does not count as the last look, so the next start looks again.
#[test]
fn a_look_that_finds_a_trial_does_not_count_as_the_last() {
    let dir = TempDir::new("trial");
    let trial = NoteState::TryingSkia {
        since: 1_800_000_000,
    };
    dir.note().write(trial).expect("kept");
    dir.note()
        .refresh_later(Duration::ZERO, || 1_800_000_001, || false)
        .wait();
    assert_eq!(dir.note().read(), Some(trial));
    assert_eq!(dir.note().looked(), None);
}

// Second review of PR 449: an app closed before its look begins calls it
// off, rather than leaving a thread that makes devices as it exits.
#[test]
fn a_look_not_begun_when_the_app_closes_is_called_off() {
    let dir = TempDir::new("called-off");
    dir.note().write(NoteState::Gpu).expect("kept");
    let looked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = looked.clone();
    let started = std::time::Instant::now();
    dir.note()
        .refresh_later(
            Duration::from_secs(60),
            || 1_800_000_000,
            move || {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                false
            },
        )
        .finish();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!looked.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(dir.note().read(), Some(NoteState::Gpu));
    assert_eq!(dir.note().looked(), None);
}

// Second review of PR 449: a start writes the note through a file of its
// own, so another's file beside it, left half-written or being written,
// is not in its way.
#[test]
fn a_start_writes_the_note_through_a_file_of_its_own() {
    let dir = TempDir::new("own-file");
    let folder = dir.0.join("SigilEdit");
    std::fs::create_dir_all(folder.join(format!("{}.new", GpuNote::FILE_NAME))).unwrap();
    dir.note().write(NoteState::NoGpu).expect("kept");
    assert_eq!(dir.note().read(), Some(NoteState::NoGpu));
    dir.note().write_looked(1_800_000_000).expect("kept");
    assert_eq!(dir.note().looked(), Some(1_800_000_000));
    let left: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains(&format!(".{}.", std::process::id())))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
