// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The renderer the Windows build starts with when `SLINT_BACKEND` is not
//! set (story 892): Skia on Direct3D 12 when a GPU offers a Direct3D 12
//! adapter, femtovg on OpenGL otherwise.
//!
//! Skia is asked for Direct3D 12 by name: left to choose, its wgpu takes
//! Vulkan where the GPU's driver has it, which Skia cannot draw with, so it
//! draws on the CPU instead. It is asked for only when a GPU offers a
//! Direct3D 12 adapter (the software adapter, WARP, does not count), as
//! Skia on Direct3D has nothing to fall back to once its window opens.
//!
//! Whether a GPU offers Direct3D 12 is known only by asking wgpu, which
//! makes a device on each adapter: about a quarter of a second, too long
//! to wait for before the window shows. So the app chooses by what the
//! starts before found, kept in a [`GpuNote`] beside the recovery file, and
//! asks again on a thread of its own once its window shows, for the next
//! start: at the first start, then once [`LOOK_EVERY_SECS`] has passed
//! since the last look ([`look_due`]). With nothing kept yet, it chooses Skia: Skia's Direct3D 12 takes
//! WARP, Windows' software Direct3D, where there is no GPU, so the app
//! starts either way, and the next start chooses femtovg.
//!
//! Skia on Direct3D makes its device only when its window first shows, and
//! Slint has no other renderer to fall back to then. So a start with Skia
//! keeps [`NoteState::TryingSkia`] before its window shows, and
//! [`NoteState::Gpu`] once the event loop has run [`SKIA_CONFIRM`] past
//! its first frames. A start that finds the
//! first still kept, Skia having failed or crashed before its first frame,
//! keeps [`NoteState::SkiaFailed`] and chooses femtovg, unless the trial
//! began less than [`TRIAL_SECS`] before, as another start of the app may
//! still be under way; a start whose
//! window or event loop fails with Skia before it is confirmed keeps that
//! too and starts the app once more, with `SLINT_BACKEND=winit-femtovg`
//! ([`start_again_with_femtovg`]). A failure after Skia is confirmed is not
//! Skia's start failing, and goes on as any other. Skia is not chosen again
//! on that machine for [`LOOK_EVERY_SECS`]; the first start after that
//! looks at the adapters, and tries Skia again if a GPU offers Direct3D 12.
//! Deleting the note, or `SLINT_BACKEND=winit-skia`, tries it sooner.
//!
//! Choosing femtovg chooses no more than that: Slint makes a window's
//! renderer when it opens the window, and if femtovg cannot start there
//! (no OpenGL 2.0 driver), Slint falls back to another of its renderers
//! itself. `SLINT_BACKEND` (`winit-skia`, `winit-femtovg`,
//! `winit-software`) still picks the renderer when it is set, and Slint
//! reads it itself then.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::Duration;

/// A renderer the app asks Slint for, through its winit backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultRenderer {
    /// Skia on Direct3D 12, through wgpu, on a GPU's adapter.
    SkiaD3d12,
    /// femtovg on OpenGL.
    Femtovg,
}

/// How long, in seconds, Skia's trial may take to draw its first frame
/// before a start that finds it takes it as failed: a first frame takes
/// under a second; a start within this of another's leaves it alone.
pub const TRIAL_SECS: u64 = 10;

/// How long the event loop runs with Skia before a start keeps that Skia
/// works: past its window's first frames, which a Skia that cannot draw
/// ends the event loop on.
pub const SKIA_CONFIRM: Duration = Duration::from_secs(1);

/// What the starts before found, as a [`GpuNote`] keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteState {
    /// A GPU offered a Direct3D 12 adapter at the last look, or Skia drew
    /// its first frame at the last start.
    Gpu,
    /// No GPU offered a Direct3D 12 adapter at the last look.
    NoGpu,
    /// A start chose Skia at `since`, in seconds since 1970, and has not
    /// drawn its first frame yet.
    TryingSkia {
        /// When the start chose Skia.
        since: u64,
    },
    /// Skia did not start, at `at`, in seconds since 1970: Skia is not
    /// tried again until a look at the adapters [`LOOK_EVERY_SECS`] later
    /// finds a GPU with Direct3D 12.
    SkiaFailed {
        /// When Skia failed.
        at: u64,
    },
}

impl NoteState {
    /// As the note's file holds it.
    pub fn text(self) -> String {
        match self {
            NoteState::Gpu => "gpu".into(),
            NoteState::NoGpu => "no gpu".into(),
            NoteState::TryingSkia { since } => format!("trying skia {since}"),
            NoteState::SkiaFailed { at } => format!("skia failed {at}"),
        }
    }

    /// From the note's file, if it holds one.
    pub fn parse(text: &str) -> Option<NoteState> {
        match text.trim() {
            "gpu" => Some(NoteState::Gpu),
            "no gpu" => Some(NoteState::NoGpu),
            other => {
                if let Some(since) = other.strip_prefix("trying skia ") {
                    since
                        .parse()
                        .ok()
                        .map(|since| NoteState::TryingSkia { since })
                } else {
                    other
                        .strip_prefix("skia failed ")?
                        .parse()
                        .ok()
                        .map(|at| NoteState::SkiaFailed { at })
                }
            }
        }
    }

    /// Whether it is a trial of Skia that began less than [`TRIAL_SECS`]
    /// before `now`, which another start may still be making.
    fn trial_under_way(self, now: u64) -> bool {
        matches!(self, NoteState::TryingSkia { since } if now.saturating_sub(since) < TRIAL_SECS)
    }
}

/// The renderer to ask for at `now` (seconds since 1970), given
/// `SLINT_BACKEND`'s value and what the starts before found, if anything.
/// None when `SLINT_BACKEND` names one, as Slint reads it itself then; Skia
/// on Direct3D 12 with nothing kept, a GPU found or another start's trial
/// under way, as it runs on WARP if no GPU does now; femtovg when no GPU
/// was found, or Skia failed or did not draw a frame.
pub fn default_renderer(
    slint_backend: Option<&OsStr>,
    kept: Option<NoteState>,
    now: u64,
) -> Option<DefaultRenderer> {
    if slint_backend.is_some_and(|value| !value.is_empty()) {
        return None;
    }
    Some(match kept {
        None | Some(NoteState::Gpu) => DefaultRenderer::SkiaD3d12,
        Some(state) if state.trial_under_way(now) => DefaultRenderer::SkiaD3d12,
        Some(NoteState::NoGpu | NoteState::TryingSkia { .. } | NoteState::SkiaFailed { .. }) => {
            DefaultRenderer::Femtovg
        }
    })
}

/// What to keep before the window shows at `now`, if anything, given what
/// was kept and the renderer chosen: Skia's trial, or that the last trial
/// never drew a frame.
pub fn note_before_show(
    kept: Option<NoteState>,
    chosen: Option<DefaultRenderer>,
    now: u64,
) -> Option<NoteState> {
    match (kept, chosen) {
        (_, Some(DefaultRenderer::SkiaD3d12)) => Some(NoteState::TryingSkia { since: now }),
        (Some(state @ NoteState::TryingSkia { .. }), _) if !state.trial_under_way(now) => {
            Some(NoteState::SkiaFailed { at: now })
        }
        _ => None,
    }
}

/// What to keep once the first frame is drawn, if anything: with Skia
/// chosen, that it works.
pub fn note_after_first_frame(chosen: Option<DefaultRenderer>) -> Option<NoteState> {
    (chosen == Some(DefaultRenderer::SkiaD3d12)).then_some(NoteState::Gpu)
}

/// How long, in seconds, the answer of a look at the adapters is taken as
/// still true: a week. A GPU added or removed is seen at the first start
/// after that, or at once by deleting the note.
pub const LOOK_EVERY_SECS: u64 = 7 * 24 * 60 * 60;

/// Whether a start that found `kept` in the note, at `now`, looks at the
/// adapters again, the last look having been at `looked`: when nothing is
/// kept yet, or the note says whether a GPU was found and the last look
/// was [`LOOK_EVERY_SECS`] or more ago (or is not known, or is later than
/// now, the clock having gone back). Not while Skia's trial is under way.
/// Once Skia failed, when that was [`LOOK_EVERY_SECS`] or more ago, so
/// that a failure kept wrongly is not kept for ever.
pub fn look_due(kept: Option<NoteState>, looked: Option<u64>, now: u64) -> bool {
    let a_week_after = |at: u64| now < at || now - at >= LOOK_EVERY_SECS;
    match kept {
        None => true,
        Some(NoteState::Gpu | NoteState::NoGpu) => looked.is_none_or(a_week_after),
        Some(NoteState::SkiaFailed { at }) => a_week_after(at),
        Some(NoteState::TryingSkia { .. }) => false,
    }
}

/// What to keep after a look at `now` at the adapters found a GPU with
/// Direct3D 12 or not, if anything: the answer, unless Skia's trial is
/// under way, or Skia failed less than [`LOOK_EVERY_SECS`] before. A GPU
/// found a week after Skia failed has Skia tried again.
pub fn note_after_look(kept: Option<NoteState>, found: bool, now: u64) -> Option<NoteState> {
    let answer = if found {
        NoteState::Gpu
    } else {
        NoteState::NoGpu
    };
    match kept {
        Some(NoteState::TryingSkia { .. }) => None,
        Some(NoteState::SkiaFailed { at }) if now >= at && now - at < LOOK_EVERY_SECS => None,
        kept if kept == Some(answer) => None,
        _ => Some(answer),
    }
}

/// What to keep when the event loop ended without an error, if anything:
/// with Skia chosen and not yet confirmed, as when the window was closed
/// or the "Not for clinical use" statement quit within its first second,
/// that Skia works, as its event loop ran and ended cleanly. Its trial,
/// left kept, would have the next start take Skia as failed.
pub fn note_after_clean_exit(
    chosen: Option<DefaultRenderer>,
    confirmed: bool,
) -> Option<NoteState> {
    (chosen == Some(DefaultRenderer::SkiaD3d12) && !confirmed).then_some(NoteState::Gpu)
}

/// Whether a look at the adapters that found the note holding `kept`
/// answered for the next start, and so counts as the last look: not while
/// a trial of Skia, which the look leaves alone, is kept, as the trial's
/// confirmation then keeps `gpu` over the look's answer.
pub fn look_counts(kept: Option<NoteState>) -> bool {
    !matches!(kept, Some(NoteState::TryingSkia { .. }))
}

/// Whether a start whose window or event loop failed, or panicked, starts
/// the app once more with femtovg: only one that chose Skia, and failed
/// before Skia was `confirmed`. After that, Skia has started, and the
/// failure is not its start's: it goes on as it is. The start again sets
/// `SLINT_BACKEND`, and so chooses nothing.
pub fn start_again_with_femtovg(chosen: Option<DefaultRenderer>, confirmed: bool) -> bool {
    chosen == Some(DefaultRenderer::SkiaD3d12) && !confirmed
}

/// Where the app keeps what its starts found about Direct3D 12: a file
/// holding a [`NoteState`]'s text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuNote(PathBuf);

impl GpuNote {
    /// The file's name, beside the recovery file.
    pub const FILE_NAME: &'static str = "direct3d-12-gpu.txt";

    /// The name of the file beside it that holds when the adapters were
    /// last looked at, in seconds since 1970.
    pub const LOOKED_FILE_NAME: &'static str = "direct3d-12-looked.txt";

    /// The note at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// What the file holds, if it holds a [`NoteState`].
    pub fn read(&self) -> Option<NoteState> {
        NoteState::parse(&std::fs::read_to_string(&self.0).ok()?)
    }

    /// Keeps `state`, by writing a file beside the note and renaming it
    /// over the note, so a start that reads it meanwhile reads the old or
    /// the new state. The file written is this process's own, so two
    /// starts writing at once do not write into one file.
    pub fn write(&self, state: NoteState) -> std::io::Result<()> {
        replace(&self.0, &state.text())
    }

    /// When the adapters were last looked at, in seconds since 1970, if
    /// known.
    pub fn looked(&self) -> Option<u64> {
        let text = std::fs::read_to_string(self.0.with_file_name(Self::LOOKED_FILE_NAME)).ok()?;
        text.trim().parse().ok()
    }

    /// Keeps that the adapters were looked at `at`, in seconds since 1970.
    pub fn write_looked(&self, at: u64) -> std::io::Result<()> {
        replace(
            &self.0.with_file_name(Self::LOOKED_FILE_NAME),
            &at.to_string(),
        )
    }

    /// [`write`](Self::write), saying on stderr when it cannot: the next
    /// start then does not know what this one found.
    pub fn keep(&self, state: NoteState) {
        if let Err(error) = self.write(state) {
            eprintln!(
                "SigilEdit: cannot keep whether Direct3D 12 works in {}: {error}",
                self.0.display()
            );
        }
    }

    /// Asks `direct3d_12_gpu` on a thread of its own, `after` from now, and
    /// keeps what [`note_after_look`] says to, and when it looked, by
    /// `clock`, in seconds since 1970, if [`look_counts`]. [`Look::finish`]
    /// or dropping the [`Look`] before then calls the look off.
    pub fn refresh_later(
        self,
        after: Duration,
        clock: impl FnOnce() -> u64 + Send + 'static,
        direct3d_12_gpu: impl FnOnce() -> bool + Send + 'static,
    ) -> Look {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            if stopped.recv_timeout(after) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                return;
            }
            let found = direct3d_12_gpu();
            let now = clock();
            let kept = self.read();
            if let Some(state) = note_after_look(kept, found, now) {
                self.keep(state);
            }
            if !look_counts(kept) {
                return;
            }
            if let Err(error) = self.write_looked(now) {
                eprintln!(
                    "SigilEdit: cannot keep when the adapters were looked at, beside {}: {error}",
                    self.0.display()
                );
            }
        });
        Look { stop, thread }
    }
}

/// Writes `text` to a file of its own beside `path` ([`written_beside`]),
/// then renames it over `path`.
fn replace(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let written = written_beside(path);
    std::fs::write(&written, text)?;
    std::fs::rename(&written, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&written);
    })
}

/// A file beside `path` for one write to it: named for the process and
/// numbered within it, so that neither another start nor another thread
/// of this one (the look, and the confirmation of Skia) writes into it.
fn written_beside(path: &std::path::Path) -> PathBuf {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let write = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{write}.new", std::process::id()));
    path.with_file_name(name)
}

/// The look at the adapters [`GpuNote::refresh_later`] started.
#[derive(Debug)]
pub struct Look {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl Look {
    /// Calls the look off if it has not begun, or waits for it to end, so
    /// the app does not exit while the note is being written.
    pub fn finish(self) {
        // Sent before the look begins, it calls it off; after, it is
        // dropped unread.
        let _ = self.stop.send(());
        self.wait();
    }

    /// Waits for the look to end, without calling it off.
    pub fn wait(self) {
        if self.thread.join().is_err() {
            eprintln!("SigilEdit: the look at the adapters failed");
        }
    }
}

/// Sets Slint's platform to the winit backend with the renderer
/// [`default_renderer`] gives, and gives that renderer; with
/// `SLINT_BACKEND` set, sets nothing.
///
/// Each `BackendSelector` is made only once the renderer is known: one
/// dropped without `select()` selects itself, with no renderer named, and
/// sets the platform, so a later selection would be refused.
pub fn select_default_renderer(
    slint_backend: Option<&OsStr>,
    kept: Option<NoteState>,
    now: u64,
) -> Result<Option<DefaultRenderer>, slint::PlatformError> {
    let Some(renderer) = default_renderer(slint_backend, kept, now) else {
        return Ok(None);
    };
    let winit = || slint::BackendSelector::new().backend_name("winit".into());
    match renderer {
        DefaultRenderer::SkiaD3d12 => winit().renderer_name("skia".into()).require_d3d().select(),
        DefaultRenderer::Femtovg => winit().renderer_name("femtovg".into()).select(),
    }?;
    Ok(Some(renderer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use DefaultRenderer::{Femtovg, SkiaD3d12};
    use NoteState::{Gpu, NoGpu};

    const NOW: u64 = 1_800_000_000;

    /// A trial of Skia that began `ago` seconds before [`NOW`].
    fn trial(ago: u64) -> NoteState {
        NoteState::TryingSkia { since: NOW - ago }
    }

    /// Skia having failed `ago` seconds before [`NOW`].
    fn failed(ago: u64) -> NoteState {
        NoteState::SkiaFailed { at: NOW - ago }
    }

    fn unset(kept: Option<NoteState>) -> Option<DefaultRenderer> {
        default_renderer(None, kept, NOW)
    }

    // Second review of PR 449: the adapters are looked at at the first
    // start, then once a week, not at every start; never during Skia's
    // trial or once it failed, which a look cannot change.
    #[test]
    fn the_adapters_are_looked_at_first_then_once_a_week() {
        assert!(look_due(None, None, NOW));
        assert!(look_due(None, Some(NOW), NOW));
        for state in [Gpu, NoGpu] {
            assert!(look_due(Some(state), None, NOW), "{state:?}, never looked");
            assert!(!look_due(Some(state), Some(NOW), NOW));
            assert!(!look_due(Some(state), Some(NOW - LOOK_EVERY_SECS + 1), NOW));
            assert!(look_due(Some(state), Some(NOW - LOOK_EVERY_SECS), NOW));
            assert!(
                look_due(Some(state), Some(NOW + 60), NOW),
                "the clock went back"
            );
        }
        assert!(!look_due(Some(trial(1)), None, NOW));
        assert!(!look_due(Some(trial(3_600)), None, NOW));
        assert!(!look_due(Some(failed(0)), None, NOW));
        // Third review of PR 449: a failed Skia is looked at again a week
        // after it failed, whenever the last look was.
        assert!(!look_due(
            Some(failed(LOOK_EVERY_SECS - 1)),
            Some(NOW - LOOK_EVERY_SECS),
            NOW
        ));
        assert!(look_due(Some(failed(LOOK_EVERY_SECS)), Some(NOW), NOW));
    }

    // Story 892: Skia on Direct3D 12 where a GPU offered it at the last
    // look, or Skia drew its first frame at the last start.
    #[test]
    fn a_gpu_with_direct3d_12_gives_skia() {
        assert_eq!(unset(Some(Gpu)), Some(SkiaD3d12));
    }

    // Where none did (WARP only, remote desktop, a VM, the pipeline's
    // agents), femtovg, which Slint falls back from itself.
    #[test]
    fn without_a_direct3d_12_gpu_femtovg() {
        assert_eq!(unset(Some(NoGpu)), Some(Femtovg));
    }

    // Review of PR 449: nothing kept yet (the first start), Skia, which
    // takes WARP where there is no GPU, so the app starts.
    #[test]
    fn not_known_yet_gives_skia() {
        assert_eq!(unset(None), Some(SkiaD3d12));
    }

    // Second review of PR 449: Skia's trial never drew a frame (it failed
    // when its window showed, or crashed), or Skia failed: femtovg.
    #[test]
    fn a_skia_trial_that_drew_no_frame_or_failed_gives_femtovg() {
        assert_eq!(unset(Some(trial(TRIAL_SECS))), Some(Femtovg));
        assert_eq!(unset(Some(trial(3_600))), Some(Femtovg));
        assert_eq!(unset(Some(failed(0))), Some(Femtovg));
    }

    // A trial begun less than TRIAL_SECS before may be another start's,
    // still under way: Skia, and the trial is not taken as failed.
    #[test]
    fn another_starts_trial_under_way_is_left_alone() {
        assert_eq!(unset(Some(trial(0))), Some(SkiaD3d12));
        assert_eq!(unset(Some(trial(TRIAL_SECS - 1))), Some(SkiaD3d12));
        assert_eq!(
            note_before_show(Some(trial(1)), Some(SkiaD3d12), NOW),
            Some(trial(0))
        );
    }

    // SLINT_BACKEND wins.
    #[test]
    fn slint_backend_set_asks_for_nothing() {
        assert_eq!(
            default_renderer(Some(OsStr::new("winit-software")), Some(NoGpu), NOW),
            None
        );
    }

    // An empty SLINT_BACKEND is as if unset, as Slint takes it.
    #[test]
    fn an_empty_slint_backend_is_unset() {
        assert_eq!(
            default_renderer(Some(OsStr::new("")), Some(NoGpu), NOW),
            Some(Femtovg)
        );
    }

    // A start with Skia keeps its trial before its window shows, whatever
    // was kept; one that finds an old trial still kept keeps that Skia
    // failed.
    #[test]
    fn before_the_window_shows_skia_is_on_trial_and_an_unfinished_trial_failed() {
        for kept in [None, Some(Gpu)] {
            assert_eq!(note_before_show(kept, Some(SkiaD3d12), NOW), Some(trial(0)));
        }
        assert_eq!(
            note_before_show(Some(trial(TRIAL_SECS)), Some(Femtovg), NOW),
            Some(failed(0))
        );
        assert_eq!(
            note_before_show(Some(trial(TRIAL_SECS)), None, NOW),
            Some(failed(0))
        );
        assert_eq!(note_before_show(Some(trial(1)), None, NOW), None);
        assert_eq!(note_before_show(Some(NoGpu), Some(Femtovg), NOW), None);
        assert_eq!(note_before_show(Some(failed(0)), Some(Femtovg), NOW), None);
        assert_eq!(note_before_show(None, None, NOW), None);
    }

    #[test]
    fn the_first_frame_confirms_skia_only() {
        assert_eq!(note_after_first_frame(Some(SkiaD3d12)), Some(Gpu));
        assert_eq!(note_after_first_frame(Some(Femtovg)), None);
        assert_eq!(note_after_first_frame(None), None);
    }

    // The look at the adapters keeps its answer when it is new, and never
    // undoes a trial under way or a failed Skia: it only enumerates
    // adapters, which a Skia that cannot present still has.
    #[test]
    fn a_look_keeps_its_answer_but_never_over_skia_failing() {
        let look = |kept, found| note_after_look(kept, found, NOW);
        assert_eq!(look(None, true), Some(Gpu));
        assert_eq!(look(None, false), Some(NoGpu));
        assert_eq!(look(Some(Gpu), false), Some(NoGpu));
        assert_eq!(look(Some(NoGpu), true), Some(Gpu));
        assert_eq!(look(Some(Gpu), true), None);
        assert_eq!(look(Some(NoGpu), false), None);
        assert_eq!(look(Some(failed(0)), true), None);
        assert_eq!(look(Some(failed(LOOK_EVERY_SECS - 1)), true), None);
        assert_eq!(look(Some(trial(1)), true), None);
        assert_eq!(look(Some(trial(1)), false), None);
    }

    // Third review of PR 449: a failure kept, wrongly or not, is not kept
    // for ever. A week after it, a look that finds a GPU has Skia tried
    // again; one that finds none keeps that.
    #[test]
    fn a_week_after_skia_failed_a_look_that_finds_a_gpu_tries_it_again() {
        let look = |kept, found| note_after_look(kept, found, NOW);
        assert_eq!(look(Some(failed(LOOK_EVERY_SECS)), true), Some(Gpu));
        assert_eq!(look(Some(failed(LOOK_EVERY_SECS)), false), Some(NoGpu));
        assert_eq!(
            unset(look(Some(failed(LOOK_EVERY_SECS)), true)),
            Some(SkiaD3d12)
        );
    }

    // A start that fails with Skia starts again with femtovg; that start
    // has SLINT_BACKEND set, so it chooses nothing and never starts again.
    #[test]
    fn only_a_failed_start_with_skia_starts_again() {
        assert!(start_again_with_femtovg(Some(SkiaD3d12), false));
        assert!(!start_again_with_femtovg(Some(Femtovg), false));
        let again = default_renderer(Some(OsStr::new("winit-femtovg")), Some(failed(0)), NOW);
        assert!(!start_again_with_femtovg(again, false));
    }

    // Third review of PR 449: a look that finds a trial of Skia kept does
    // not count as the last look: the trial's confirmation keeps gpu over
    // its answer, and the next start looks again.
    #[test]
    fn a_look_blocked_by_a_trial_does_not_count() {
        assert!(!look_counts(Some(trial(1))));
        for kept in [None, Some(Gpu), Some(NoGpu), Some(failed(0))] {
            assert!(look_counts(kept), "{kept:?}");
        }
    }

    // Third review of PR 449: each write has a file of its own, also two
    // threads of one process writing at once.
    #[test]
    fn each_write_has_a_file_of_its_own() {
        let path = std::path::Path::new("SigilEdit").join(GpuNote::FILE_NAME);
        let (first, second) = (written_beside(&path), written_beside(&path));
        assert_ne!(first, second);
        for written in [first, second] {
            assert_eq!(written.parent(), path.parent());
            let name = written.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                name.starts_with(&format!("{}.{}.", GpuNote::FILE_NAME, std::process::id())),
                "{name}"
            );
        }
    }

    // Third review of PR 449: a start with Skia that ends cleanly within
    // its first second (its window closed, the statement quit) does not
    // leave its trial for the next start to take as failed.
    #[test]
    fn a_clean_exit_before_skia_is_confirmed_keeps_that_it_works() {
        assert_eq!(note_after_clean_exit(Some(SkiaD3d12), false), Some(Gpu));
        assert_eq!(note_after_clean_exit(Some(SkiaD3d12), true), None);
        assert_eq!(note_after_clean_exit(Some(Femtovg), false), None);
        assert_eq!(note_after_clean_exit(None, false), None);
        // The next start, a minute later, tries Skia again.
        let kept = note_after_clean_exit(Some(SkiaD3d12), false);
        assert_eq!(default_renderer(None, kept, NOW + 60), Some(SkiaD3d12));
    }

    // Third review of PR 449: a panic or an error of the event loop once
    // Skia is confirmed, even an hour in, is not Skia failing to start: it
    // goes on as it is, and Skia is kept.
    #[test]
    fn a_failure_after_skia_is_confirmed_is_not_skias() {
        assert!(!start_again_with_femtovg(Some(SkiaD3d12), true));
    }

    #[test]
    fn each_state_reads_back_as_written_and_nothing_else_reads() {
        for state in [Gpu, NoGpu, trial(5), failed(0), failed(7)] {
            assert_eq!(NoteState::parse(&state.text()), Some(state));
            assert_eq!(
                NoteState::parse(&format!(
                    "{}
",
                    state.text()
                )),
                Some(state)
            );
        }
        for text in [
            "maybe",
            "",
            "trying skia",
            "trying skia soon",
            "skia failed",
            "skia failed later",
        ] {
            assert_eq!(NoteState::parse(text), None, "{text:?}");
        }
    }
}
