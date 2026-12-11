// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Headless mode (12.9): SigilEdit's core serving agents with no window.
//!
//! `sigiledit --headless-agent`, which the `sigiledit-mcp` bridge starts
//! when no SigilEdit is listening, runs [`run`]: the app's own [`Session`]
//! on a platform with no display ([`HeadlessPlatform`]), its window built
//! and never shown, so every tool runs the same operations as the UI does
//! (12.2). It listens on the user's own socket or pipe as the app does, and
//! ends once its last connection has closed and no tool call is running.
//! Agent access must be on in the settings, or it ends at once; it changes
//! no setting itself. It also ends at once while SigilEdit is open with its
//! window ([`app_is_open`]), even one that does not listen, so an unreviewed
//! run never happens with the window open.
//!
//! An unreviewed run is limited ([`registry`] wraps every tool):
//!
//! - Only a client the user allowed before, with the app open, may connect:
//!   there is no window to ask in (`sigiledit_mcp::handler`).
//! - Only the tools of [`HEADLESS_TOOLS`] are offered: the read tools,
//!   `open_files` (inside the agent folders, 12.10), the tag tools, the RT
//!   semantic tools, `regenerate_uids`, `deidentify`, `dry_run` and
//!   `request_save`. A tool added later is not offered until it is listed.
//! - Edits stay pending in the headless session until a copy is written.
//! - `request_save` never saves in place ([`save_refusal`]): in place is
//!   refused before anything runs. Copies need no approval: they are
//!   written at once into the output folder, the agent's edits included.
//! - Every write, copies and de-identified copies alike, goes into the
//!   output folder the user set up in advance, and only while that folder
//!   lies inside an agent folder ([`write_refusal`], 12.10). With no output
//!   folder set, every write is refused.
//!
//! The run's [`RunJournal`] gathers its dry runs, its change logs and what
//! was refused; when the run ends, its report and record go to the job
//! history ([`crate::jobs`]), which Window › Job History lists.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use sigiledit_mcp::{AgentFolders, SessionContext, Tool, ToolRegistry, Transport};
use sigiledit_model::workspace::display_path;
use sigiledit_save::SaveMode;
use slint::PlatformError;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{EventLoopProxy, Platform, WindowAdapter};

use super::AgentView;
use super::rt_tools::NO_OUTPUT_FOLDER;
use crate::jobs::{DeidRun, JobRecord, JobStore, RunReport};
use crate::links::NoLinks;
use crate::recovery::RecoveryStore;
use crate::session::{Loader, NoPicker, Opener, Session};
use crate::settings::{SettingsStore, SharedSettings};

/// The argument that starts SigilEdit headless; the bridge passes it.
pub const FLAG: &str = sigiledit_mcp::bridge::HEADLESS_FLAG;

/// The tools a headless run offers: see the module documentation.
pub const HEADLESS_TOOLS: &[&str] = &[
    // Reads.
    "ping",
    "open_files",
    "list_patients",
    "list_studies",
    "list_series",
    "get_tags",
    "summarize_rt",
    "get_reference_graph",
    "check_references",
    "run_validation",
    "dry_run",
    // Tag edits (12.4).
    "set_element",
    "add_element",
    "delete_element",
    "add_sequence_item",
    "remove_sequence_item",
    "bulk_edit",
    // RT semantic edits (5.5).
    "set_beam_angle",
    "shift_isocenter",
    "scale_mu",
    "rename_structure",
    "recolor_structure",
    // UID regeneration and de-identification, and copies.
    "regenerate_uids",
    "deidentify",
    "request_save",
];

/// What a request to save in place is answered headless.
pub const IN_PLACE_REFUSED: &str = "SigilEdit is running headless, without its window, so no \
     one reviews this run: it never saves in place (12.9). Ask for mode copies to write copies \
     into the output folder. Nothing was written.";

/// How long a headless core waits for its first connection before it
/// ends.
pub const FIRST_CONNECTION_WAIT: Duration = Duration::from_secs(30);

/// How often the host checks whether its last connection has closed.
const WATCH_EVERY: Duration = Duration::from_millis(100);

/// Why a write by a headless run is refused with the agent folders and
/// output folder `folders`; `None` when it may write. It writes only into
/// the output folder, set up in advance, and only while that lies inside
/// an agent folder (12.10).
pub fn write_refusal(folders: &AgentFolders) -> Option<String> {
    let Some(output) = folders.output() else {
        return Some(NO_OUTPUT_FOLDER.to_owned());
    };
    let agent = AgentFolders::from_parts(folders.list().iter().cloned(), None);
    match agent.check(output) {
        Ok(_) => None,
        Err(_) => Some(format!(
            "SigilEdit is running headless and writes only inside the agent folders (12.10): \
             the output folder {} is outside every agent folder. The user sets the folders in \
             Tools › Agent Access (MCP). Nothing was written.",
            display_path(output)
        )),
    }
}

/// Why a headless save in `mode` is refused with `folders`; `None` for
/// copies it may write. In place is always refused ([`IN_PLACE_REFUSED`]).
pub fn save_refusal(mode: SaveMode, folders: &AgentFolders) -> Option<String> {
    match mode {
        SaveMode::InPlace => Some(IN_PLACE_REFUSED.to_owned()),
        SaveMode::Copies => write_refusal(folders),
    }
}

/// Why the headless rules refuse the call of `tool` with `arguments`,
/// before it runs; `None` when it may run.
fn refusal(tool: &str, arguments: &Value, folders: &AgentFolders) -> Option<String> {
    match tool {
        "request_save" => {
            let mode = match arguments.get("mode") {
                Some(Value::String(mode)) if mode == "copies" => SaveMode::Copies,
                // `in_place` is the default.
                Some(Value::String(mode)) if mode == "in_place" => SaveMode::InPlace,
                None | Some(Value::Null) => SaveMode::InPlace,
                // Anything else the tool refuses itself.
                Some(_) => return None,
            };
            save_refusal(mode, folders)
        }
        "deidentify" => write_refusal(folders),
        _ => None,
    }
}

/// One headless run's journal: what it did, for its report and its record
/// ([`RunReport`]). Shared by the tools' threads and the UI thread.
#[derive(Debug)]
pub struct RunJournal {
    report: Mutex<RunReport>,
    /// Tool calls running now.
    busy: AtomicUsize,
    /// Tool calls made, `ping` aside.
    calls: AtomicUsize,
}

impl Default for RunJournal {
    fn default() -> Self {
        Self::new()
    }
}

impl RunJournal {
    /// The journal of a run starting now.
    pub fn new() -> Self {
        Self {
            report: Mutex::new(RunReport::starting_now()),
            busy: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, RunReport> {
        self.report.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes the report with `change`.
    pub fn update(&self, change: impl FnOnce(&mut RunReport)) {
        change(&mut self.lock());
    }

    /// The report as it is now.
    pub fn report(&self) -> RunReport {
        self.lock().clone()
    }

    /// How many tool calls are running now.
    pub fn busy(&self) -> usize {
        self.busy.load(Ordering::SeqCst)
    }

    /// Whether any tool but `ping` was called: a run that called none
    /// leaves no job.
    pub fn called(&self) -> bool {
        self.calls.load(Ordering::SeqCst) > 0
    }
}

/// Notes the end of a de-identification, `outcome`, in `journal`: the
/// copies written and the change report, or the failure.
pub(crate) fn note_deid(
    journal: &RunJournal,
    outcome: &Result<crate::deid_run::RunOutcome, crate::deid_run::RunError>,
) {
    let not_written = |refused: &[crate::deid_run::Refused]| -> Vec<(String, String)> {
        refused
            .iter()
            .map(|refused| (refused.name.clone(), refused.reason.clone()))
            .collect()
    };
    let (written, change_report, refused, failure) = match outcome {
        Ok(outcome) => (
            Some(outcome.written),
            std::fs::read_to_string(&outcome.report_csv).unwrap_or_default(),
            not_written(&outcome.refused),
            None,
        ),
        Err(error) => (
            None,
            String::new(),
            not_written(&error.refused),
            Some(error.reason.clone()),
        ),
    };
    journal.update(|run| {
        if let Some(last) = run.deids.last_mut().filter(|last| last.written.is_none()) {
            last.written = written;
            last.change_report = change_report;
            last.not_written = refused;
        } else {
            run.deids.push(DeidRun {
                files: 0,
                output: PathBuf::new(),
                written,
                change_report,
                not_written: refused,
            });
        }
        if run.failure.is_none() {
            run.failure = failure;
        }
    });
}

/// The tools a headless run offers, reading `view` and noting each call in
/// its journal: those of [`HEADLESS_TOOLS`], each behind the headless
/// rules. See the module documentation.
pub fn registry(view: Arc<AgentView>) -> ToolRegistry {
    let mut all = ToolRegistry::with_builtins();
    super::tools::register(&mut all, view.clone());
    let mut offered = ToolRegistry::empty();
    for name in HEADLESS_TOOLS {
        if let Some(tool) = all.get(name) {
            offered.add(guarded(tool.clone(), view.clone()));
        }
    }
    offered
}

/// `tool`, behind the headless rules, its calls noted in `view`'s journal.
fn guarded(tool: Tool, view: Arc<AgentView>) -> Tool {
    let name = tool.name;
    let inner = tool.run.clone();
    Tool {
        run: Arc::new(move |arguments: &Value, context: &dyn SessionContext| {
            let journal = view.journal();
            if let Some(journal) = &journal
                && name != "ping"
            {
                journal.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(client) = context.client() {
                    journal.update(|run| run.add_client(client));
                }
            }
            let not_done = |reason: &str| {
                if let Some(journal) = &journal
                    && crate::jobs::Action::of_tool(name).is_some()
                {
                    journal.update(|run| run.refused.push(format!("{name}: {reason}")));
                }
            };
            if let Some(reason) = refusal(name, arguments, &context.folders()) {
                not_done(&reason);
                return Err(reason);
            }
            if let Some(journal) = &journal {
                journal.busy.fetch_add(1, Ordering::SeqCst);
            }
            let result = inner(arguments, context);
            if let Some(journal) = &journal {
                if result.is_ok() {
                    journal.update(|run| run.done(name));
                }
                journal.busy.fetch_sub(1, Ordering::SeqCst);
            }
            match &result {
                Err(reason) => not_done(reason),
                Ok(value) if value["isError"] == Value::Bool(true) => {
                    not_done(value["content"][0]["text"].as_str().unwrap_or_default());
                }
                Ok(_) => {}
            }
            result
        }),
        ..tool
    }
}

/// A headless run in a session: see the module documentation. The
/// binary's [`run`] drives one; tests drive one on the testing backend.
pub struct HeadlessHost {
    session: Session,
    journal: Arc<RunJournal>,
    jobs: Option<JobStore>,
    /// Whether a connection was ever open.
    seen: Cell<bool>,
    started: Instant,
}

impl HeadlessHost {
    /// Serves agents headless from `session`, on `transport`, keeping the
    /// run's record in `jobs`. Agent access is turned on in the session's
    /// own settings, which the host never writes to a file.
    pub fn start(session: Session, transport: Arc<dyn Transport>, jobs: Option<JobStore>) -> Self {
        let journal = Arc::new(RunJournal::new());
        let access = session.agent();
        access.go_headless(journal.clone());
        access.set_transport(transport);
        access.set_access(true);
        Self {
            session,
            journal,
            jobs,
            seen: Cell::new(false),
            started: Instant::now(),
        }
    }

    /// The session the agents edit.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The run's journal.
    pub fn journal(&self) -> Arc<RunJournal> {
        self.journal.clone()
    }

    /// Why it does not listen; `None` when it does.
    pub fn not_listening(&self) -> Option<String> {
        let access = self.session.agent();
        (!access.listening()).then(|| access.error())
    }

    /// Whether the run is over: its last connection has closed and no tool
    /// call is running, or no connection came within `wait`.
    pub fn finished(&self, wait: Duration) -> bool {
        let open = self.session.agent().connections();
        // A connection that came and went between two checks still made
        // its calls.
        if open > 0 || self.journal.called() {
            self.seen.set(true);
        }
        let idle = open == 0 && self.journal.busy() == 0;
        (self.seen.get() && idle) || (!self.seen.get() && self.started.elapsed() > wait)
    }

    /// Ends the run: stops listening, and records it in the job history
    /// when a tool was called. The record, when one was written.
    pub fn finish(self) -> Option<JobRecord> {
        let access = self.session.agent();
        access.stop_headless();
        if !self.journal.called() {
            return None;
        }
        let jobs = self.jobs.as_ref()?;
        match jobs.record(&self.journal.report()) {
            Ok(record) => Some(record),
            Err(error) => {
                eprintln!(
                    "SigilEdit could not record the headless run in {}: {error}",
                    jobs.dir().display()
                );
                None
            }
        }
    }
}

/// How a headless core ended.
#[derive(Debug, PartialEq, Eq)]
pub enum HeadlessEnd {
    /// It served its connections, or none came in time.
    Served,
    /// Agent access is off in the settings: it never listened.
    AccessOff,
    /// It could not listen, as when SigilEdit already listens: why.
    NotListening(String),
    /// SigilEdit is open with its window ([`app_is_open`]): an agent is
    /// served there, reviewed, and never headless.
    AppOpen,
}

/// Whether SigilEdit is open with its window: another running copy holds
/// the claim on the recovery file `store` ([`RecoveryStore::claim`]), which
/// the windowed app takes for as long as it runs and a headless core never
/// takes. The window may be open without listening, as while a headless run
/// held the socket, so the socket alone does not tell. When the claim
/// cannot be checked, as on a file system without locks, it is taken as
/// not open.
pub fn app_is_open(store: &RecoveryStore) -> bool {
    matches!(store.claim(), Ok(None))
}

/// `sigiledit --headless-agent`: see the module documentation. Sets the
/// display-less platform, so it must run before any window is made.
pub fn run() -> Result<HeadlessEnd, PlatformError> {
    let stored = SharedSettings::load(SettingsStore::default_location()).get();
    if !stored.agent_access {
        return Ok(HeadlessEnd::AccessOff);
    }
    // 12.9 allows unreviewed runs only while the window is not open.
    if RecoveryStore::default_location().is_some_and(|store| app_is_open(&store)) {
        return Ok(HeadlessEnd::AppOpen);
    }
    slint::platform::set_platform(Box::new(HeadlessPlatform::new()))
        .map_err(|error| PlatformError::Other(error.to_string()))?;
    // A copy in memory: the run changes no setting on disk. Access is
    // turned on once the session is headless, so the windowed server never
    // starts.
    let settings = SharedSettings::load(None);
    settings.update(|settings| {
        *settings = stored;
        settings.agent_access = false;
    });
    let session = crate::build_session(
        settings,
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Background,
            links: Rc::new(NoLinks),
            disk: Rc::new(crate::disk::StdDisk),
        },
    )?;
    let data_dir = RecoveryStore::default_location().map(|store| store.data_dir());
    if let Some(dir) = &data_dir {
        session.keep_change_logs(dir.clone());
    }
    let Some(transport) = super::user_transport() else {
        return Ok(HeadlessEnd::NotListening(
            "this system names no folder for the socket".to_owned(),
        ));
    };
    let host = Rc::new(HeadlessHost::start(
        session,
        transport,
        data_dir.as_deref().map(JobStore::in_data_dir),
    ));
    if let Some(why) = host.not_listening() {
        return Ok(HeadlessEnd::NotListening(why));
    }
    let watch = slint::Timer::default();
    let watched = host.clone();
    watch.start(slint::TimerMode::Repeated, WATCH_EVERY, move || {
        if watched.finished(FIRST_CONNECTION_WAIT) {
            let _ = slint::quit_event_loop();
        }
    });
    slint::run_event_loop()?;
    watch.stop();
    drop(watch);
    if let Ok(host) = Rc::try_unwrap(host) {
        host.finish();
    }
    Ok(HeadlessEnd::Served)
}

/// The work waiting for the headless event loop, and whether it is to end.
#[derive(Default)]
struct Queue {
    state: Mutex<QueueState>,
    wake: Condvar,
}

#[derive(Default)]
struct QueueState {
    tasks: VecDeque<Box<dyn FnOnce() + Send>>,
    quit: bool,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, task: Box<dyn FnOnce() + Send>) {
        self.lock().tasks.push_back(task);
        self.wake.notify_all();
    }

    fn quit(&self) {
        self.lock().quit = true;
        self.wake.notify_all();
    }

    /// The tasks waiting, and whether to end, waiting up to `wait` for
    /// either; ending is taken, so a later loop runs again.
    fn take(&self, wait: Duration) -> (Vec<Box<dyn FnOnce() + Send>>, bool) {
        let mut state = self.lock();
        if state.tasks.is_empty() && !state.quit {
            state = self
                .wake
                .wait_timeout(state, wait)
                .map(|(state, _)| state)
                .unwrap_or_else(|e| e.into_inner().0);
        }
        let quit = std::mem::take(&mut state.quit);
        (state.tasks.drain(..).collect(), quit)
    }
}

/// A Slint platform with no display: windows draw nowhere and are never
/// shown, and the event loop runs timers and the work other threads hand
/// it, until it is told to end.
pub struct HeadlessPlatform {
    queue: Arc<Queue>,
}

impl Default for HeadlessPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl HeadlessPlatform {
    /// The platform.
    pub fn new() -> Self {
        Self {
            queue: Arc::default(),
        }
    }
}

/// The longest the loop sleeps with nothing to do.
const IDLE_WAIT: Duration = Duration::from_millis(250);

impl Platform for HeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }

    fn run_event_loop(&self) -> Result<(), PlatformError> {
        loop {
            slint::platform::update_timers_and_animations();
            let wait = slint::platform::duration_until_next_timer_update()
                .map_or(IDLE_WAIT, |next| next.min(IDLE_WAIT));
            let (tasks, quit) = self.queue.take(wait);
            for task in tasks {
                task();
            }
            if quit {
                return Ok(());
            }
        }
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy(self.queue.clone())))
    }
}

/// Hands work to the headless event loop from any thread.
struct Proxy(Arc<Queue>);

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        self.0.quit();
        Ok(())
    }

    fn invoke_from_event_loop(
        &self,
        event: Box<dyn FnOnce() + Send>,
    ) -> Result<(), slint::EventLoopError> {
        self.0.push(event);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sigiledit_mcp::SessionKind;

    /// The folders: one agent folder, `agent`, and the output folder.
    fn folders(agent: &std::path::Path, output: Option<PathBuf>) -> AgentFolders {
        AgentFolders::from_parts([agent.to_path_buf()], output)
    }

    /// A folder of its own for one test, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("sigiledit-headless-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("agent").join("out")).unwrap();
            std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // @req-12.9 @unit: a headless core does not start while the windowed
    // app holds its recovery claim, even when the window does not listen.
    #[test]
    fn a_headless_core_does_not_start_while_the_window_is_open() {
        let dir = Dir::new("app-open");
        let store = RecoveryStore::new(dir.0.join("recovery.json"));
        assert!(!app_is_open(&store), "no window");
        {
            let _window = store.claim().unwrap().expect("the window claims it");
            assert!(app_is_open(&store));
        }
        assert!(!app_is_open(&store), "the window has closed");
        // Checking took no claim of its own: the window can still take it.
        let _window = store.claim().unwrap().expect("free for the window");
    }

    // @req-12.9 @unit: headless, a save in place is always refused, even
    // of files inside the agent folders; copies are refused with no output
    // folder set, or one outside every agent folder, and allowed into one
    // inside.
    #[test]
    fn headless_writes_copies_only_into_the_output_folder() {
        let dir = Dir::new("rules");
        let agent = dir.0.join("agent");
        let inside = folders(&agent, Some(agent.join("out")));
        assert_eq!(
            save_refusal(SaveMode::InPlace, &inside).as_deref(),
            Some(IN_PLACE_REFUSED)
        );
        assert_eq!(save_refusal(SaveMode::Copies, &inside), None);
        assert_eq!(write_refusal(&inside), None);

        let none = folders(&agent, None);
        assert_eq!(
            save_refusal(SaveMode::Copies, &none).as_deref(),
            Some(NO_OUTPUT_FOLDER)
        );
        assert_eq!(write_refusal(&none).as_deref(), Some(NO_OUTPUT_FOLDER));
        assert_eq!(
            save_refusal(SaveMode::InPlace, &none).as_deref(),
            Some(IN_PLACE_REFUSED)
        );

        let outside = folders(&agent, Some(dir.0.join("elsewhere")));
        let refused = write_refusal(&outside).unwrap();
        assert!(refused.contains("outside every agent folder"), "{refused}");
        assert!(
            refused.contains(&display_path(&dir.0.join("elsewhere"))),
            "{refused}"
        );
        assert_eq!(
            save_refusal(SaveMode::Copies, &outside),
            Some(refused.clone())
        );
        let no_agent = AgentFolders::from_parts([], Some(agent.join("out")));
        assert!(write_refusal(&no_agent).is_some(), "no agent folder");
    }

    // @req-12.9 @unit: the rules read request_save's mode, in place by
    // default, and stop deidentify; other tools pass.
    #[test]
    fn the_rules_stop_writes_before_they_run() {
        let dir = Dir::new("refusal");
        let agent = dir.0.join("agent");
        let set = folders(&agent, Some(agent.join("out")));
        assert_eq!(
            refusal("request_save", &json!({}), &set).as_deref(),
            Some(IN_PLACE_REFUSED)
        );
        assert_eq!(
            refusal("request_save", &json!({ "mode": "in_place" }), &set).as_deref(),
            Some(IN_PLACE_REFUSED)
        );
        assert_eq!(
            refusal("request_save", &json!({ "mode": "copies" }), &set),
            None
        );
        assert_eq!(
            refusal("request_save", &json!({ "mode": 7 }), &set),
            None,
            "the tool refuses a mode it cannot read"
        );
        let unset = folders(&agent, None);
        assert_eq!(
            refusal("deidentify", &json!({}), &unset).as_deref(),
            Some(NO_OUTPUT_FOLDER)
        );
        assert_eq!(refusal("deidentify", &json!({}), &set), None);
        assert_eq!(refusal("set_element", &json!({}), &unset), None);
    }

    /// A context for calling the tools directly.
    struct Context {
        folders: AgentFolders,
    }

    impl SessionContext for Context {
        fn kind(&self) -> SessionKind {
            SessionKind::Headless
        }
        fn access_on(&self) -> bool {
            true
        }
        fn knows_client(&self, _: &str) -> bool {
            true
        }
        fn folders(&self) -> AgentFolders {
            self.folders.clone()
        }
        fn client(&self) -> Option<&str> {
            Some("Test Agent")
        }
    }

    // @req-12.9 @unit: a headless run offers the tag tools, the RT
    // semantic tools, UID regeneration, de-identification, dry runs, the
    // read tools and copies, and nothing else; an in-place save is refused
    // before it reaches the session, and noted for the report.
    #[test]
    fn the_headless_tools_are_limited_and_noted() {
        let view = Arc::new(AgentView::new());
        let tools = registry(view.clone());
        let mut offered = tools.names();
        offered.sort_unstable();
        let mut listed = HEADLESS_TOOLS.to_vec();
        listed.sort_unstable();
        assert_eq!(offered, listed);
        let mut all = ToolRegistry::with_builtins();
        super::super::tools::register(&mut all, view.clone());
        assert_eq!(
            all.names().len(),
            HEADLESS_TOOLS.len(),
            "every tool so far is offered headless"
        );

        let journal = Arc::new(RunJournal::new());
        view.set_journal(Some(journal.clone()));
        let dir = Dir::new("tools");
        let context = Context {
            folders: folders(&dir.0.join("agent"), None),
        };
        let ping = tools.get("ping").unwrap();
        assert!((ping.run)(&json!({}), &context).is_ok());
        assert!(!journal.called(), "ping is not a call of the run");
        let save = tools.get("request_save").unwrap();
        let refused = (save.run)(&json!({ "mode": "in_place" }), &context).unwrap_err();
        assert_eq!(refused, IN_PLACE_REFUSED);
        assert!(journal.called());
        assert_eq!(journal.busy(), 0);
        let report = journal.report();
        assert_eq!(report.client, "Test Agent");
        assert_eq!(
            report.refused,
            [format!("request_save: {IN_PLACE_REFUSED}")]
        );
        assert!(report.actions.is_empty(), "nothing was done");
        let deid = tools.get("deidentify").unwrap();
        let refused = (deid.run)(&json!({ "patient": 0 }), &context).unwrap_err();
        assert_eq!(refused, NO_OUTPUT_FOLDER);
    }

    // @req-12.9 @unit: a de-identification's end is noted on the run it
    // started; a failure becomes the run's Result.
    #[test]
    fn a_deidentification_end_is_noted() {
        let journal = RunJournal::new();
        journal.update(|run| {
            run.deids.push(DeidRun {
                files: 4,
                output: PathBuf::from("out"),
                written: None,
                change_report: String::new(),
                not_written: Vec::new(),
            })
        });
        note_deid(
            &journal,
            &Err(crate::deid_run::RunError {
                reason: "Failed at file 3, nothing written".to_owned(),
                refused: Vec::new(),
                cancelled: false,
            }),
        );
        let report = journal.report();
        assert_eq!(report.deids.len(), 1);
        assert_eq!(report.deids[0].files, 4);
        assert_eq!(
            report.failure.as_deref(),
            Some("Failed at file 3, nothing written")
        );
    }

    // @req-12.9 @unit: the headless loop runs what other threads hand it,
    // in order, and ends when told.
    #[test]
    fn the_loop_queue_runs_work_in_order_and_ends() {
        let queue = Arc::new(Queue::default());
        let proxy = Proxy(queue.clone());
        let done = Arc::new(Mutex::new(Vec::new()));
        for n in 0..3 {
            let done = done.clone();
            let proxy = Proxy(queue.clone());
            std::thread::spawn(move || {
                proxy
                    .invoke_from_event_loop(Box::new(move || done.lock().unwrap().push(n)))
                    .unwrap();
            })
            .join()
            .unwrap();
        }
        let (tasks, quit) = queue.take(Duration::ZERO);
        assert!(!quit);
        for task in tasks {
            task();
        }
        assert_eq!(*done.lock().unwrap(), [0, 1, 2]);
        proxy.quit_event_loop().unwrap();
        let (tasks, quit) = queue.take(Duration::from_secs(5));
        assert!(tasks.is_empty() && quit);
        let (_, again) = queue.take(Duration::ZERO);
        assert!(!again, "ending is taken once");
    }
}
