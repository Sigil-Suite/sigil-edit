// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What an agent's tools read, shared with the server's threads (12.3).
//!
//! The workspace lives on the UI thread, so the tools never touch it. The
//! UI thread publishes a copy of it ([`Workspace::snapshot`]) to the
//! [`AgentView`] whenever it changes while agent access is on, with the
//! IHE-RO profiles selected; the tools read that copy.
//!
//! The view also holds the session's unmask choice, in memory only: it is
//! never written to the settings, so every start of SigilEdit, and every
//! time agent access is turned on again, masks identifying values.
//!
//! Opening files for an agent (`open_files`) reads them on the tool's own
//! thread, as the background loader does, and hands what was read to the
//! UI thread, which adds it to the workspace and answers with the report.
//!
//! The edit tools and `request_save` ([`super::edit_tools`]) hand their
//! request to the UI thread the same way ([`AgentView::submit_edit`],
//! [`AgentView::submit_save`]): the workspace is changed and saved only
//! there. An edit waits up to [`EDIT_TIMEOUT`]: once that passes, the edit
//! is cancelled, so the UI thread never applies it later, unless the UI
//! thread has already taken it, in which case the tool waits for its
//! answer ([`JobState`]). A save waits, with no timeout, until the user
//! answers the *Agent asks to save* prompt, or the request is dropped as
//! agent access is turned off or its connection closes.
//!
//! In a headless run (12.9) the view also holds the run's journal
//! ([`AgentView::journal`]), which the tools and the UI thread add to as
//! the run goes, for its report and its place in the job history.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sigiledit_model::{FileSource, LoadBatch, OpenReport, Profile, Workspace};
use sigiledit_save::SaveMode;

use super::edit_tools::{EditOp, EditOutcome, SaveOutcome};
use super::rt_tools::{DeidSpec, DryRunSpec};

/// How long `open_files` waits for the UI thread to add what it read.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(120);
/// How long an edit tool waits for the UI thread to apply its edit.
pub const EDIT_TIMEOUT: Duration = Duration::from_secs(120);
/// What a save request is answered with when it is dropped unanswered: the
/// connection closed, or agent access was turned off.
pub const SAVE_DROPPED: &str = "The save request ended without an answer: agent access was turned off or the connection \
     closed. Nothing was written.";

/// What the UI thread answers an edit with: what it did, or why it was
/// refused, in which case nothing changed.
pub type EditAnswer = Result<EditOutcome, String>;
/// What the UI thread answers a save with: what was written, or why
/// nothing was (*rejected by user*, or the save's own error).
pub type SaveAnswer = Result<SaveOutcome, String>;

/// What the tool says when its edit was not applied in time.
pub const EDIT_LATE: &str = "SigilEdit did not apply the edit in time. It was cancelled: nothing \
                             was changed.";

/// Where an edit job stands, shared by the tool waiting for it and the UI
/// thread, so exactly one of them decides its fate.
#[derive(Clone, Debug, Default)]
pub struct JobState(Arc<AtomicU8>);

const PENDING: u8 = 0;
const CANCELLED: u8 = 1;
const TAKEN: u8 = 2;

impl JobState {
    /// The UI thread takes the job to apply it: whether it may, that is,
    /// the tool has not cancelled it.
    pub fn take(&self) -> bool {
        self.0
            .compare_exchange(PENDING, TAKEN, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// The tool gives up waiting: whether the job is cancelled, so it is
    /// never applied. `false` once the UI thread has taken it.
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(PENDING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// Whether the tool cancelled the job.
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst) == CANCELLED
    }
}

/// An edit tool's request, waiting for the UI thread.
pub struct EditJob {
    /// The tool that asks, named on the command it makes (12.8).
    pub tool: &'static str,
    /// What to do.
    pub op: EditOp,
    /// Where the answer goes.
    pub reply: mpsc::Sender<EditAnswer>,
    /// Whether the tool still waits for it: see [`JobState`].
    pub state: JobState,
}

/// `request_save`'s request, waiting for the UI thread and the user.
pub struct SaveJob {
    /// The server's connection that asks; `None` outside a server.
    pub connection: Option<u64>,
    /// The client that asks, as the prompt names it.
    pub client: String,
    /// In place, or copies to the output folder.
    pub mode: SaveMode,
    /// Where the answer goes.
    pub reply: mpsc::Sender<SaveAnswer>,
}

/// What the UI thread answers `dry_run` with: what a save would do, or
/// why it cannot be worked out.
pub type DryRunAnswer = Result<sigiledit_save::DryRun, String>;
/// What the UI thread answers `deidentify` with: the run to make, checked
/// as the *De-identify* dialog checks it, or why it cannot start.
pub type DeidAnswer = Result<crate::deid_run::RunInput, String>;

/// `dry_run`'s request: read only, it changes nothing.
pub struct DryRunJob {
    /// What to work out.
    pub spec: DryRunSpec,
    /// Where the answer goes.
    pub reply: mpsc::Sender<DryRunAnswer>,
}

/// `deidentify`'s request to the UI thread, for the run to make.
pub struct DeidJob {
    /// The settings the tool read.
    pub spec: DeidSpec,
    /// The folder the copies go into, inside the output folder.
    pub output: PathBuf,
    /// Where the answer goes.
    pub reply: mpsc::Sender<DeidAnswer>,
}

/// A request a tool hands to the UI thread.
pub enum AgentRequest {
    /// An edit tool's edit.
    Edit(EditJob),
    /// `request_save`.
    Save(SaveJob),
    /// `dry_run`.
    DryRun(DryRunJob),
    /// `deidentify`, for the run to make.
    Deid(DeidJob),
}

/// What the UI thread answers an open with: the report, or why it could
/// not add the files.
pub type OpenAnswer = Result<OpenReport, String>;

/// Files read for an agent, waiting for the UI thread to add them.
pub struct OpenRequest {
    /// What was read.
    pub batch: LoadBatch,
    /// Where the answer goes.
    pub reply: mpsc::Sender<OpenAnswer>,
}

/// Wakes the UI thread to take what waits for it.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The workspace as last published, and the profiles selected then.
#[derive(Default)]
struct Published {
    workspace: Option<Arc<Workspace>>,
    profiles: BTreeSet<Profile>,
}

/// See the module documentation.
#[derive(Default)]
pub struct AgentView {
    published: Mutex<Published>,
    unmasked: AtomicBool,
    opens: Mutex<Vec<OpenRequest>>,
    requests: Mutex<Vec<AgentRequest>>,
    /// The connections that closed: a save one of them asked for is moot.
    closed: Mutex<HashSet<u64>>,
    files: Mutex<Option<Arc<dyn FileSource>>>,
    wake: Mutex<Option<Wake>>,
    /// The headless run's journal; `None` with the app's window.
    journal: Mutex<Option<Arc<super::headless::RunJournal>>>,
}

/// Locks `mutex`, through a poisoned lock: what it holds stays whole.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl AgentView {
    /// A view with nothing published, masking.
    pub fn new() -> Self {
        Self::default()
    }

    /// Publishes `workspace` and `profiles`, unless what was published last
    /// has the same revision and profiles.
    pub fn publish(&self, workspace: &Workspace, profiles: &BTreeSet<Profile>) {
        let mut published = lock(&self.published);
        let current = published
            .workspace
            .as_ref()
            .is_some_and(|shown| shown.revision() == workspace.revision())
            && published.profiles == *profiles;
        if current {
            return;
        }
        published.workspace = Some(Arc::new(workspace.snapshot()));
        published.profiles = profiles.clone();
    }

    /// Forgets what was published, as when agent access is turned off.
    pub fn clear(&self) {
        *lock(&self.published) = Published::default();
    }

    /// The workspace as last published; an empty one when none was.
    pub fn workspace(&self) -> Arc<Workspace> {
        lock(&self.published).workspace.clone().unwrap_or_default()
    }

    /// The IHE-RO profiles selected when the workspace was last published.
    pub fn profiles(&self) -> BTreeSet<Profile> {
        lock(&self.published).profiles.clone()
    }

    /// The headless run's journal (12.9); `None` with the app's window,
    /// which keeps none.
    pub fn journal(&self) -> Option<Arc<super::headless::RunJournal>> {
        lock(&self.journal).clone()
    }

    /// Keeps `journal` for the headless run from now on.
    pub(crate) fn set_journal(&self, journal: Option<Arc<super::headless::RunJournal>>) {
        *lock(&self.journal) = journal;
    }

    /// Whether the user unmasked identifying values for this session.
    pub fn unmasked(&self) -> bool {
        self.unmasked.load(Ordering::SeqCst)
    }

    /// Unmasks, or masks again. Only the warning's confirm unmasks
    /// ([`crate::agent::AgentAccess::confirm_unmask`]).
    pub(crate) fn set_unmasked(&self, unmasked: bool) {
        self.unmasked.store(unmasked, Ordering::SeqCst);
    }

    /// Where `open_files` reads files from, and how it wakes the UI thread.
    pub fn connect_opener(&self, files: Arc<dyn FileSource>, wake: Wake) {
        *lock(&self.files) = Some(files);
        *lock(&self.wake) = Some(wake);
    }

    /// Reads `paths`, already checked against the agent folders, hands what
    /// was read to the UI thread, and waits for its report.
    pub fn open(&self, paths: &[PathBuf]) -> OpenAnswer {
        let files = lock(&self.files)
            .clone()
            .ok_or_else(|| "SigilEdit cannot open files for agents here.".to_owned())?;
        let open = self.workspace().locations();
        let batch = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sigiledit_model::open::read(paths, &*files, &open)
        }))
        .map_err(|_| "SigilEdit could not read the files.".to_owned())?;
        let (reply, answer) = mpsc::channel();
        lock(&self.opens).push(OpenRequest { batch, reply });
        if let Some(wake) = lock(&self.wake).clone() {
            wake();
        }
        answer
            .recv_timeout(OPEN_TIMEOUT)
            .map_err(|_| "SigilEdit did not add the files in time.".to_owned())?
    }

    /// The opens waiting for the UI thread.
    pub fn take_opens(&self) -> Vec<OpenRequest> {
        std::mem::take(&mut *lock(&self.opens))
    }

    /// Hands `request` to the UI thread and wakes it; refused at once when
    /// no session is connected to take it.
    fn submit(&self, request: AgentRequest) -> Result<(), String> {
        let Some(wake) = lock(&self.wake).clone() else {
            return Err("SigilEdit cannot edit files for agents here.".to_owned());
        };
        lock(&self.requests).push(request);
        wake();
        Ok(())
    }

    /// Hands the edit `op` of `tool` to the UI thread, and waits up to
    /// [`EDIT_TIMEOUT`] for its answer.
    pub fn submit_edit(&self, tool: &'static str, op: EditOp) -> EditAnswer {
        self.submit_edit_within(tool, op, EDIT_TIMEOUT)
    }

    /// [`AgentView::submit_edit`], waiting up to `timeout`. Once it passes,
    /// the edit is cancelled and answered [`EDIT_LATE`]: the UI thread
    /// never applies it. If the UI thread took it first, the tool waits for
    /// its answer instead, so the agent is never told an edit that was made
    /// was not.
    pub fn submit_edit_within(
        &self,
        tool: &'static str,
        op: EditOp,
        timeout: Duration,
    ) -> EditAnswer {
        let (reply, answer) = mpsc::channel();
        let state = JobState::default();
        self.submit(AgentRequest::Edit(EditJob {
            tool,
            op,
            reply,
            state: state.clone(),
        }))?;
        match answer.recv_timeout(timeout) {
            Ok(answer) => answer,
            Err(mpsc::RecvTimeoutError::Timeout) if state.cancel() => Err(EDIT_LATE.to_owned()),
            Err(mpsc::RecvTimeoutError::Timeout) => answer
                .recv()
                .map_err(|_| "SigilEdit ended the edit without an answer.".to_owned())?,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("SigilEdit ended the edit without an answer.".to_owned())
            }
        }
    }

    /// Hands a save in `mode`, asked for by `client` on the server's
    /// `connection`, to the UI thread, and waits for the user's answer,
    /// with no timeout. A request dropped unanswered, as when its
    /// connection closes, is answered [`SAVE_DROPPED`].
    pub fn submit_save(&self, connection: Option<u64>, client: &str, mode: SaveMode) -> SaveAnswer {
        let (reply, answer) = mpsc::channel();
        self.submit(AgentRequest::Save(SaveJob {
            connection,
            client: client.to_owned(),
            mode,
            reply,
        }))?;
        answer.recv().map_err(|_| SAVE_DROPPED.to_owned())?
    }

    /// Hands `dry_run`'s `spec` to the UI thread, and waits up to
    /// [`EDIT_TIMEOUT`] for what a save would do.
    pub fn submit_dry_run(&self, spec: DryRunSpec) -> DryRunAnswer {
        let (reply, answer) = mpsc::channel();
        self.submit(AgentRequest::DryRun(DryRunJob { spec, reply }))?;
        answer
            .recv_timeout(EDIT_TIMEOUT)
            .map_err(|_| "SigilEdit did not work out the dry run in time.".to_owned())?
    }

    /// Hands `deidentify`'s `spec` to the UI thread, writing into `output`,
    /// and waits up to [`EDIT_TIMEOUT`] for the run to make.
    pub fn submit_deid(&self, spec: DeidSpec, output: PathBuf) -> DeidAnswer {
        let (reply, answer) = mpsc::channel();
        self.submit(AgentRequest::Deid(DeidJob {
            spec,
            output,
            reply,
        }))?;
        answer
            .recv_timeout(EDIT_TIMEOUT)
            .map_err(|_| "SigilEdit did not prepare the de-identification in time.".to_owned())?
    }

    /// The server's connection `connection` closed: a save it asked for
    /// and that still waits is dropped.
    pub fn close_connection(&self, connection: u64) {
        lock(&self.closed).insert(connection);
    }

    /// Whether the connection `connection` closed.
    pub fn is_closed(&self, connection: Option<u64>) -> bool {
        connection.is_some_and(|connection| lock(&self.closed).contains(&connection))
    }

    /// The edits and saves waiting for the UI thread, oldest first.
    pub fn take_requests(&self) -> Vec<AgentRequest> {
        std::mem::take(&mut *lock(&self.requests))
    }

    /// Drops every request waiting, as agent access is turned off: each
    /// tool waiting is answered that its request ended.
    pub fn drop_requests(&self) {
        lock(&self.requests).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req-12.3 @unit: a fresh view is masked and empty; publishing the
    // same revision and profiles again keeps the copy, a new revision or
    // other profiles replace it, and clearing forgets it.
    #[test]
    fn publishing_follows_the_revision_and_profiles() {
        let view = AgentView::new();
        assert!(!view.unmasked());
        assert!(view.workspace().files().is_empty());
        let workspace = Workspace::new();
        let none = BTreeSet::new();
        view.publish(&workspace, &none);
        let first = view.workspace();
        view.publish(&workspace, &none);
        assert!(Arc::ptr_eq(&first, &view.workspace()), "kept");
        let tppc = BTreeSet::from([Profile::Tppc]);
        view.publish(&workspace, &tppc);
        assert!(!Arc::ptr_eq(&first, &view.workspace()), "replaced");
        assert_eq!(view.profiles(), tppc);
        view.clear();
        assert!(view.profiles().is_empty());
        view.set_unmasked(true);
        assert!(view.unmasked());
    }

    // @req-12.3 @unit: without an opener, an open is refused at once.
    #[test]
    fn an_open_without_an_opener_is_refused() {
        let view = AgentView::new();
        assert!(view.open(&[PathBuf::from("x")]).is_err());
        assert!(view.take_opens().is_empty());
    }

    // @req-12.7 @unit: without a session, edits and saves are refused at
    // once; with one, a save waits for its answer and a dropped request
    // tells the tool it ended.
    #[test]
    fn requests_wait_for_the_ui_thread_and_a_dropped_save_ends() {
        let view = Arc::new(AgentView::new());
        let op = EditOp::Delete {
            file: sigiledit_model::FileId(0),
            path: "(0008,0080)".to_owned(),
        };
        assert!(view.submit_edit("delete_element", op).is_err());
        assert!(
            view.submit_save(None, "Test Agent", SaveMode::InPlace)
                .is_err()
        );
        assert!(view.take_requests().is_empty());

        let woken = Arc::new(AtomicBool::new(false));
        let flag = woken.clone();
        view.connect_opener(
            Arc::new(sigiledit_model::StdFs),
            Arc::new(move || flag.store(true, Ordering::SeqCst)),
        );
        let waiting = view.clone();
        let save = std::thread::spawn(move || {
            waiting.submit_save(Some(7), "Test Agent", SaveMode::Copies)
        });
        let job = loop {
            if let Some(AgentRequest::Save(job)) = view.take_requests().pop() {
                break job;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(woken.load(Ordering::SeqCst));
        assert_eq!(job.client, "Test Agent");
        assert_eq!(job.connection, Some(7));
        assert!(!view.is_closed(Some(7)));
        view.close_connection(7);
        assert!(view.is_closed(Some(7)));
        assert!(!view.is_closed(None));
        assert_eq!(job.mode, SaveMode::Copies);
        drop(job);
        assert_eq!(save.join().unwrap(), Err(SAVE_DROPPED.to_owned()));
    }

    // @req-12.4 @unit: a job's fate is decided once: taken, it cannot be
    // cancelled; cancelled, it cannot be taken.
    #[test]
    fn a_job_is_taken_or_cancelled_once() {
        let state = JobState::default();
        assert!(state.take());
        assert!(!state.cancel());
        assert!(!state.cancelled());
        let state = JobState::default();
        assert!(state.cancel());
        assert!(state.cancelled());
        assert!(!state.take());
    }

    // @req-12.4 @unit: an edit not taken in time is cancelled: its tool is
    // told so, and the job, taken later, says it must not be applied.
    #[test]
    fn an_edit_not_taken_in_time_is_cancelled() {
        let view = AgentView::new();
        view.connect_opener(Arc::new(sigiledit_model::StdFs), Arc::new(|| {}));
        let op = EditOp::Delete {
            file: sigiledit_model::FileId(0),
            path: "(0008,0080)".to_owned(),
        };
        let answer = view.submit_edit_within("delete_element", op, Duration::from_millis(50));
        assert_eq!(answer, Err(EDIT_LATE.to_owned()));
        let Some(AgentRequest::Edit(job)) = view.take_requests().pop() else {
            panic!("the job is still queued");
        };
        assert!(job.state.cancelled());
        assert!(!job.state.take(), "never applied");
    }
}
