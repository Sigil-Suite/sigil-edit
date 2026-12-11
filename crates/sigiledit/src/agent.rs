// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Agent access (12.1), in the desktop app only: the web build compiles
//! none of this, and links no MCP code.
//!
//! [`AgentAccess`] listens for the `sigiledit-mcp` bridge while agent
//! access is on, and only then: off on a fresh installation, it is turned
//! on in Tools › Agent Access (MCP)…. It listens on the user's own local
//! socket (macOS, Linux) or named pipe (Windows, [`pipe`]); never on a TCP
//! or HTTP port. Every request goes through `sigiledit_mcp`'s one handler,
//! with its two gates, on the server's own threads; the window is touched
//! only on the UI thread, when the server's events arrive there.
//!
//! - The first time a client connects, the consent prompt (*Allow an
//!   agent to connect?*) asks the user. Its tool calls wait, unanswered,
//!   until the user chooses. *Allow* remembers the client, by its name, so
//!   it is not asked again. *Deny*, and Esc, refuse it and close the
//!   connection; it is asked again the next time.
//! - The status bar shows *Agent: off*, *Agent: on* (listening) or *Agent:
//!   connected* (an allowed client is connected).
//! - The agent folders and output folder (12.10) are set in the panel and
//!   the prompt. They limit agents only: the user's own opening and saving
//!   never consult them.
//! - The read tools ([`tools`], 12.3) read the copy of the workspace the
//!   session publishes to the [`AgentView`] while access is on. Identifying
//!   values are masked unless the user ticks *Show unmasked patient data
//!   for this session* and confirms the *Show unmasked patient data to the
//!   agent?* warning. The choice is held in memory only, never in the
//!   settings, so it ends when SigilEdit quits or agent access is turned
//!   off.
//! - The tag tools ([`edit_tools`], 12.4) and the RT and workflow tools
//!   ([`rt_tools`], 12.5, 12.6) run the UI's own operations on the UI
//!   thread, as commands from the agent named with the tool: they land in
//!   pending changes and write nothing. An edit its tool stopped waiting
//!   for ([`view::EDIT_TIMEOUT`]) is never applied. The one tool that
//!   writes, `deidentify`, writes copies into the output folder only.
//! - `request_save` (12.7) shows the *Agent asks to save* prompt, one
//!   request at a time, the oldest first, and the tool waits, with no
//!   timeout, for the user. *Approve save* runs the app's one save; *Deny*,
//!   and Esc, answer [`edit_tools::REJECTED`] and the edits stay pending;
//!   *Review changes* hides the prompt and shows pending changes, and the
//!   status bar's *Agent asks to save* brings the prompt back. Turning
//!   agent access off ends every request waiting, unanswered, and so does
//!   the close of the connection that asked, for its own requests: the
//!   prompt goes and the request can no longer be approved. A save in
//!   place is refused, before the prompt and again at *Approve save*, while
//!   any file it would write lies outside the agent folders (12.10); the
//!   user's own saves are never checked.
//! - Headless ([`headless`], 12.9): with no SigilEdit open, the bridge
//!   starts `sigiledit --headless-agent`, the same session with its window
//!   never shown. Only clients allowed before may connect, nothing is
//!   prompted for, a save in place is refused, copies are written at once
//!   into the output folder, which must lie inside an agent folder, and
//!   every run leaves a report and a record in the job history
//!   ([`crate::jobs`]).

pub mod edit_tools;
pub mod headless;
#[cfg(windows)]
pub mod pipe;
pub mod rt_tools;
pub mod tools;
pub mod view;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(not(windows))]
use sigiledit_mcp::Endpoint;
use sigiledit_mcp::{
    AgentFolders, Server, ServerEvent, SessionContext, SessionKind, ToolRegistry, Transport,
};
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{LoadBatch, OpenReport, Profile, Workspace};
use sigiledit_save::SaveMode;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use self::edit_tools::{EditOp, REJECTED, SAVE_WAITING};
pub use self::view::AgentView;
use self::view::{AgentRequest, EditAnswer, SAVE_DROPPED, SaveAnswer};
use crate::session::Picker;
use crate::settings::{SharedSettings, UiSettings};
use crate::ui::AppWindow;

/// How often the window tries again to listen while access is on and it
/// could not, as while a headless run (12.9) holds the socket or pipe. It
/// is shorter than the bridge waits after starting a headless core, so the
/// bridge reaches the window once the run has ended.
pub const LISTEN_RETRY: std::time::Duration = std::time::Duration::from_secs(1);

/// The status bar's text while agent access is off.
pub const OFF_TEXT: &str = "Agent: off";
/// The status bar's text while SigilEdit listens for agents.
pub const ON_TEXT: &str = "Agent: on";
/// The status bar's text while an allowed agent is connected.
pub const CONNECTED_TEXT: &str = "Agent: connected";

/// Where agent access stands, as the status bar shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    /// Agent access is off, or SigilEdit cannot listen.
    Off,
    /// SigilEdit listens, and no allowed agent is connected.
    On,
    /// At least one allowed agent is connected.
    Connected,
}

impl AgentState {
    /// The state for agent access switched on (`access`), SigilEdit
    /// listening (`listening`), and `allowed` allowed connections open.
    pub fn of(access: bool, listening: bool, allowed: usize) -> Self {
        match (access && listening, allowed) {
            (false, _) => Self::Off,
            (true, 0) => Self::On,
            (true, _) => Self::Connected,
        }
    }

    /// The status bar's text.
    pub fn text(self) -> &'static str {
        match self {
            Self::Off => OFF_TEXT,
            Self::On => ON_TEXT,
            Self::Connected => CONNECTED_TEXT,
        }
    }
}

/// The app's local socket or named pipe, as the app listens on it and the
/// bridge reaches it: on macOS and Linux the socket at `path`; on Windows
/// the pipe whose random name is written to the name file at `path`
/// ([`sigiledit_mcp::pipe_name`]).
pub fn local_transport(path: PathBuf) -> Arc<dyn Transport> {
    #[cfg(windows)]
    {
        Arc::new(pipe::PipeTransport::new(
            sigiledit_mcp::pipe_name::NameFile::new(path),
        ))
    }
    #[cfg(not(windows))]
    {
        Arc::new(Endpoint::new(path))
    }
}

/// The user's own socket or pipe; `None` when the environment names no
/// folder for it.
pub(crate) fn user_transport() -> Option<Arc<dyn Transport>> {
    #[cfg(windows)]
    {
        let file = sigiledit_mcp::pipe_name::NameFile::for_user()?;
        Some(local_transport(file.path().to_path_buf()))
    }
    #[cfg(not(windows))]
    {
        Some(local_transport(Endpoint::for_user()?.path().to_path_buf()))
    }
}

/// What the handler reads of the session: the settings it needs, copied
/// by the UI thread whenever they change, for the server's threads, and
/// whether the session runs headless (12.9).
#[derive(Default)]
struct SessionSettings {
    snapshot: Mutex<Snapshot>,
    headless: AtomicBool,
}

#[derive(Default)]
struct Snapshot {
    on: bool,
    clients: Vec<String>,
    folders: AgentFolders,
}

impl SessionSettings {
    fn lock(&self) -> MutexGuard<'_, Snapshot> {
        self.snapshot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Copies what the handler reads of `settings`.
    fn update(&self, settings: &UiSettings) {
        *self.lock() = Snapshot {
            on: settings.agent_access,
            clients: settings.agent_clients.clone(),
            folders: folders(settings),
        };
    }
}

impl SessionContext for SessionSettings {
    fn kind(&self) -> SessionKind {
        if self.headless.load(Ordering::SeqCst) {
            SessionKind::Headless
        } else {
            SessionKind::Windowed
        }
    }
    fn access_on(&self) -> bool {
        self.lock().on
    }
    fn knows_client(&self, client: &str) -> bool {
        self.lock().clients.iter().any(|known| known == client)
    }
    fn folders(&self) -> AgentFolders {
        self.lock().folders.clone()
    }
}

/// The agent folders and output folder of `settings`.
pub fn folders(settings: &UiSettings) -> AgentFolders {
    AgentFolders::from_parts(
        settings.agent_folders.iter().cloned(),
        settings.agent_output_folder.clone(),
    )
}

/// A client waiting for the user's choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// The server's connection.
    pub connection: u64,
    /// The client's name.
    pub client: String,
}

/// What the *Agent asks to save* prompt says of the pending changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSummary {
    /// How many commands are pending.
    pub count: usize,
    /// The title of the first.
    pub first_title: String,
    /// How many files they change.
    pub files: usize,
    /// One warning per RTDOSE the edits make stale (5.7).
    pub stale: Vec<String>,
}

/// What an agent that asks to save is told when nothing is pending, or
/// nothing is left pending while its request waits.
pub(crate) const NOTHING_PENDING: &str =
    "Nothing is pending in SigilEdit: there is nothing to save.";

impl SaveSummary {
    /// What is pending in `workspace` now; `None` when nothing is.
    pub fn of(workspace: &Workspace) -> Option<Self> {
        let pending = workspace.pending();
        let first = pending.first()?;
        Some(Self {
            count: pending.len(),
            first_title: first.description.title.clone(),
            files: workspace.pending_files().len(),
            stale: crate::save_dialog::stale_doses(workspace)
                .iter()
                .map(|dose| sigiledit_save::stale_note(&dose.name))
                .collect(),
        })
    }
}

/// An agent's request to save, waiting for the user's answer.
#[derive(Debug)]
pub struct SaveAsk {
    /// The server's connection that asks: its close drops the request.
    pub connection: Option<u64>,
    /// The client that asks.
    pub client: String,
    /// In place, or copies.
    pub mode: SaveMode,
    /// Where copies go: the output folder, as set when it asked.
    pub folder: Option<PathBuf>,
    /// What is pending now: worked out again after every change while the
    /// request waits, so the prompt is live ([`AgentAccess::publish`]).
    pub summary: SaveSummary,
    /// Where the answer goes.
    reply: mpsc::Sender<SaveAnswer>,
}

impl SaveAsk {
    /// The request line: *‹client› wants to save 1 pending edit: ‹title›*,
    /// and *and N more* after the title when there are several.
    pub fn request_text(&self) -> String {
        let summary = &self.summary;
        let more = match summary.count.saturating_sub(1) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        format!(
            "{} wants to save {}: {}{more}.",
            self.client,
            count_text(summary.count, "pending edit", "pending edits"),
            summary.first_title
        )
    }

    /// The mode line before the folder: *Mode: save in place* or *Mode:
    /// write copies to*.
    pub fn mode_text(&self) -> &'static str {
        match self.mode {
            SaveMode::InPlace => "Mode: save in place",
            SaveMode::Copies => "Mode: write copies to",
        }
    }

    /// The folder copies go to, as the app shows paths; empty in place.
    pub fn folder_text(&self) -> String {
        match (self.mode, &self.folder) {
            (SaveMode::Copies, Some(folder)) => folder.display().to_string(),
            _ => String::new(),
        }
    }

    /// The mode line after the folder: *· 1 file*.
    pub fn files_text(&self) -> String {
        format!("· {}", count_text(self.summary.files, "file", "files"))
    }
}

/// Saves in the mode, copies to the folder, and answers on the sender once
/// the save has ended.
pub(crate) type SaveHook = Box<dyn Fn(SaveMode, Option<PathBuf>, mpsc::Sender<SaveAnswer>)>;

/// What agent access asks of the session it belongs to, on the UI thread.
pub(crate) struct SessionHooks {
    /// Publishes the workspace to the view ([`AgentAccess::publish`]).
    pub(crate) publish: Box<dyn Fn()>,
    /// Adds files read for an agent to the workspace, and reports the open.
    pub(crate) open: Box<dyn Fn(LoadBatch) -> OpenReport>,
    /// Runs an edit tool's edit, named with the tool.
    pub(crate) edit: Box<dyn Fn(&'static str, EditOp) -> EditAnswer>,
    /// What a save would cover, for the prompt; why none can run now.
    pub(crate) ask_save: Box<dyn Fn() -> Result<SaveSummary, String>>,
    /// *Approve save*: saves in the mode, copies to the folder, and
    /// answers once the save has ended.
    pub(crate) save: SaveHook,
    /// *Review changes*: shows pending changes.
    pub(crate) review: Box<dyn Fn()>,
    /// Where each file with pending edits lies on disk: a save in place
    /// writes there. Reads only.
    pub(crate) pending_paths: Box<dyn Fn() -> Vec<PathBuf>>,
    /// `dry_run`: what a save would do now. Stages and writes nothing.
    pub(crate) dry_run: Box<dyn Fn(rt_tools::DryRunSpec) -> view::DryRunAnswer>,
    /// `deidentify`: the run to make into the folder, checked as the
    /// *De-identify* dialog checks it. Writes nothing.
    pub(crate) deid: Box<dyn Fn(rt_tools::DeidSpec, PathBuf) -> view::DeidAnswer>,
}

/// Why an agent's save in place of the pending files at `paths` is refused
/// by the agent folders `folders` (12.10); `None` when every one lies
/// inside them. The user's own saves are never checked.
pub fn in_place_refusal(folders: &AgentFolders, paths: &[PathBuf]) -> Option<String> {
    let outside: Vec<&PathBuf> = paths
        .iter()
        .filter(|path| folders.check(path).is_err())
        .collect();
    let first = outside.first()?;
    let more = match outside.len() - 1 {
        0 => String::new(),
        more => format!(" and {}", count_text(more, "other file", "other files")),
    };
    Some(format!(
        "SigilEdit refuses to save in place: {}{more} would be written outside the agent \
         folders, and an agent writes only inside them (12.10). Ask for mode copies to write \
         copies into the output folder instead. Nothing was written.",
        sigiledit_model::workspace::display_path(first)
    ))
}

/// Agent access in one workspace window: see the module documentation.
pub struct AgentAccess {
    window: slint::Weak<AppWindow>,
    settings: SharedSettings,
    picker: Rc<dyn Picker>,
    transport: RefCell<Option<Arc<dyn Transport>>>,
    context: Arc<SessionSettings>,
    /// The tools offered: every tool with the window; those a headless run
    /// allows, headless ([`headless::registry`]).
    tools: RefCell<Arc<ToolRegistry>>,
    server: RefCell<Option<Server>>,
    /// Why SigilEdit could not listen, while access is on.
    error: RefCell<String>,
    /// The server's events, until the UI thread takes them.
    events: Arc<Mutex<Vec<ServerEvent>>>,
    /// The clients waiting for the user's choice, the prompt's first.
    prompts: RefCell<VecDeque<Prompt>>,
    /// What the tools read, and the session's unmask choice.
    view: Arc<AgentView>,
    /// The session's side, once connected.
    hooks: RefCell<Option<SessionHooks>>,
    /// The agents' requests to save, waiting for the user, the prompt's
    /// first.
    save_asks: RefCell<VecDeque<SaveAsk>>,
    /// Whether *Review changes* hid the prompt of the first request.
    save_ask_hidden: std::cell::Cell<bool>,
    /// Tries again to listen, every [`LISTEN_RETRY`], with the window.
    retry: slint::Timer,
}

impl Drop for AgentAccess {
    fn drop(&mut self) {
        // Stopping closes every connection: a prompt left open counts as
        // Deny.
        if let Some(mut server) = self.server.take() {
            server.stop();
        }
    }
}

impl AgentAccess {
    /// Agent access for `window`, on `settings`, picking folders with
    /// `picker`, listening on the user's own endpoint. It listens at once
    /// when the settings have access on.
    pub(crate) fn connect(
        window: &AppWindow,
        settings: SharedSettings,
        picker: Rc<dyn Picker>,
    ) -> Rc<Self> {
        let view = Arc::new(AgentView::new());
        let mut tools = ToolRegistry::with_builtins();
        tools::register(&mut tools, view.clone());
        let access = Rc::new(Self {
            window: window.as_weak(),
            context: Arc::default(),
            tools: RefCell::new(Arc::new(tools)),
            view,
            hooks: RefCell::default(),
            transport: RefCell::new(user_transport()),
            settings,
            picker,
            server: RefCell::default(),
            error: RefCell::default(),
            events: Arc::default(),
            prompts: RefCell::default(),
            save_asks: RefCell::default(),
            save_ask_hidden: std::cell::Cell::new(false),
            retry: slint::Timer::default(),
        });
        access.connect_window(window);
        let this = Rc::downgrade(&access);
        access
            .retry
            .start(slint::TimerMode::Repeated, LISTEN_RETRY, move || {
                if let Some(this) = this.upgrade() {
                    this.retry_listening();
                }
            });
        access.context.update(&access.settings.get());
        if access.settings.get().agent_access {
            access.start();
        }
        access.sync();
        access
    }

    fn connect_window(self: &Rc<Self>, window: &AppWindow) {
        let this = Rc::downgrade(self);
        let with = move |action: fn(&Self)| {
            let this = this.clone();
            move || {
                if let Some(this) = this.upgrade() {
                    action(&this);
                }
            }
        };
        window.on_agent_arrived(with(Self::take_events));
        window.on_agent_allow(with(Self::allow));
        window.on_agent_deny(with(Self::deny));
        window.on_agent_add_folder(with(Self::pick_folder));
        window.on_agent_choose_output(with(Self::pick_output));
        window.on_agent_clear_output(with(|this| this.set_output(None)));
        window.on_agent_access_requested(with(Self::open_panel));
        window.on_agent_unmask_confirmed(with(Self::confirm_unmask));
        window.on_agent_unmask_cancelled(with(Self::cancel_unmask));
        window.on_agent_save_approve(with(Self::approve_save));
        window.on_agent_save_deny(with(Self::deny_save));
        window.on_agent_save_review(with(Self::review_save));
        window.on_agent_save_show(with(Self::show_save));
        let this = Rc::downgrade(self);
        window.on_agent_unmask_toggled(move |on| {
            if let Some(this) = this.upgrade() {
                this.request_unmask(on);
            }
        });
        let this = Rc::downgrade(self);
        window.on_agent_access_toggled(move |on| {
            if let Some(this) = this.upgrade() {
                this.set_access(on);
            }
        });
        let this = Rc::downgrade(self);
        window.on_agent_remove_folder(move |index| {
            if let Some(this) = this.upgrade() {
                this.remove_folder(index);
            }
        });
    }

    /// Runs headless from now on (12.9), noting the run in `journal`: the
    /// handler refuses clients not allowed before, only the headless tools
    /// are offered, and saves follow the headless rules. Stops listening
    /// first, if it was; turn access on to listen again.
    pub(crate) fn go_headless(&self, journal: Arc<headless::RunJournal>) {
        self.retry.stop();
        self.stop();
        self.context.headless.store(true, Ordering::SeqCst);
        *self.tools.borrow_mut() = Arc::new(headless::registry(self.view.clone()));
        self.view.set_journal(Some(journal));
        self.sync();
    }

    /// Whether it runs headless.
    pub fn headless(&self) -> bool {
        self.context.headless.load(Ordering::SeqCst)
    }

    /// Ends a headless run: stops listening and closes every connection,
    /// leaving the settings as they are.
    pub(crate) fn stop_headless(&self) {
        self.stop();
        self.sync();
    }

    /// With the window, while access is on and it could not listen, tries
    /// again, so that it takes the socket or pipe over once a headless run
    /// (12.9) that held it has ended: otherwise the next agent's bridge
    /// would start a headless core while the window is open. Headless, or
    /// with access off, it does nothing.
    pub(crate) fn retry_listening(&self) {
        if self.headless() || self.listening() || !self.settings.get().agent_access {
            return;
        }
        self.start();
        if self.listening() {
            self.sync();
        }
    }

    /// Whether it listens now.
    pub fn listening(&self) -> bool {
        self.server.borrow().is_some()
    }

    /// How many connections are open, allowed or not.
    pub fn connections(&self) -> usize {
        self.server.borrow().as_ref().map_or(0, Server::connections)
    }

    /// Listens on `transport` from now on, in place of the user's own
    /// endpoint: tests listen elsewhere. Listening again if it was.
    pub fn set_transport(&self, transport: Arc<dyn Transport>) {
        let listening = self.stop();
        *self.transport.borrow_mut() = Some(transport);
        if listening || self.settings.get().agent_access {
            self.start();
        }
        self.sync();
    }

    /// Turns agent access on or off, remembers it, and starts or stops
    /// listening. Turning it off closes every connection, masks identifying
    /// values again and forgets the workspace the tools read.
    pub fn set_access(&self, on: bool) {
        self.settings.update(|settings| settings.agent_access = on);
        self.context.update(&self.settings.get());
        if on {
            self.start();
            self.republish();
        } else {
            self.stop();
            self.view.set_unmasked(false);
            self.view.clear();
            if let Some(window) = self.window.upgrade() {
                window.set_agent_unmask_warning_open(false);
            }
        }
        self.sync();
    }

    /// Connects the session: how the workspace is published to the tools,
    /// and how files an agent opens are added. Publishes it at once.
    pub(crate) fn connect_session(
        &self,
        hooks: SessionHooks,
        files: Arc<dyn sigiledit_model::FileSource>,
    ) {
        let window = self.window.clone();
        self.view.connect_opener(
            files,
            Arc::new(move || {
                let _ = window.upgrade_in_event_loop(|window| window.invoke_agent_arrived());
            }),
        );
        *self.hooks.borrow_mut() = Some(hooks);
        self.republish();
    }

    /// Asks the session to publish the workspace.
    fn republish(&self) {
        if let Some(hooks) = self.hooks.borrow().as_ref() {
            (hooks.publish)();
        }
    }

    /// Publishes `workspace` and `profiles` to the tools while agent access
    /// is on; nothing while it is off, so no copy is made then. The
    /// requests to save waiting show what is pending now.
    pub fn publish(&self, workspace: &Workspace, profiles: &std::collections::BTreeSet<Profile>) {
        if self.settings.get().agent_access {
            self.view.publish(workspace, profiles);
        }
        self.refresh_save_asks(workspace);
    }

    /// After a change to `workspace`, the prompt's request and mode lines
    /// and stale-dose warnings show what is pending now, as the design page
    /// asks ("The count and the edit description are live"), and as
    /// *Approve save* would save it. With nothing left pending, each request
    /// waiting is answered [`NOTHING_PENDING`].
    fn refresh_save_asks(&self, workspace: &Workspace) {
        if self.save_asks.borrow().is_empty() {
            return;
        }
        match SaveSummary::of(workspace) {
            Some(summary) => {
                for ask in self.save_asks.borrow_mut().iter_mut() {
                    ask.summary = summary.clone();
                }
            }
            None => {
                let asks = std::mem::take(&mut *self.save_asks.borrow_mut());
                self.save_ask_hidden.set(false);
                for ask in asks {
                    let _ = ask.reply.send(Err(NOTHING_PENDING.to_owned()));
                }
            }
        }
        self.sync();
    }

    /// What the tools read.
    pub fn view(&self) -> Arc<AgentView> {
        self.view.clone()
    }

    /// Whether identifying values are shown to agents unmasked, for this
    /// session.
    pub fn unmasked(&self) -> bool {
        self.view.unmasked()
    }

    /// *Show unmasked patient data for this session* ticked (`on`): opens
    /// the *Show unmasked patient data to the agent?* warning, and nothing
    /// is unmasked until it is confirmed. Unticked: masks again at once.
    pub fn request_unmask(&self, on: bool) {
        if let Some(window) = self.window.upgrade() {
            window.set_agent_unmask_warning_open(on && !self.view.unmasked());
        }
        if !on {
            self.view.set_unmasked(false);
        }
        self.sync();
    }

    /// The warning's *Show unmasked data*: unmasks for this session. Held
    /// in memory only, never in the settings.
    pub fn confirm_unmask(&self) {
        self.view.set_unmasked(true);
        if let Some(window) = self.window.upgrade() {
            window.set_agent_unmask_warning_open(false);
        }
        self.sync();
    }

    /// The warning's *Cancel*, or Esc: nothing is unmasked.
    pub fn cancel_unmask(&self) {
        if let Some(window) = self.window.upgrade() {
            window.set_agent_unmask_warning_open(false);
        }
        self.sync();
    }

    /// Where agent access stands now.
    pub fn state(&self) -> AgentState {
        let server = self.server.borrow();
        AgentState::of(
            self.settings.get().agent_access,
            server.is_some(),
            server.as_ref().map_or(0, Server::allowed),
        )
    }

    /// Why SigilEdit could not listen; empty when it listens or access is
    /// off.
    pub fn error(&self) -> String {
        self.error.borrow().clone()
    }

    /// The clients waiting for the user's choice, the prompt's first.
    pub fn prompts(&self) -> Vec<Prompt> {
        self.prompts.borrow().iter().cloned().collect()
    }

    /// How many agents' requests to save wait for the user.
    pub fn save_asks(&self) -> usize {
        self.save_asks.borrow().len()
    }

    /// The request line of the save request the prompt shows; `None` when
    /// none waits.
    pub fn save_ask_text(&self) -> Option<String> {
        self.save_asks.borrow().front().map(SaveAsk::request_text)
    }

    /// Takes the server's events: a client to ask about joins the prompts,
    /// a closed connection leaves them, and the window shows the state.
    pub fn take_events(&self) {
        let events = std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()));
        for event in events {
            match event {
                // The server reports a close from the reading thread, so
                // it can come before the ask for a line the client sent
                // just before it hung up: that prompt would be for no one.
                ServerEvent::AskConsent { connection, .. }
                    if self.view.is_closed(Some(connection)) => {}
                // Headless, the handler refuses a client not allowed
                // before; should one still be asked about, it is denied,
                // as there is no one to ask.
                ServerEvent::AskConsent { connection, .. } if self.headless() => {
                    if let Some(server) = self.server.borrow().as_ref() {
                        server.decide(connection, false);
                    }
                }
                ServerEvent::AskConsent { connection, client } => {
                    self.prompts
                        .borrow_mut()
                        .push_back(Prompt { connection, client });
                }
                ServerEvent::Closed { connection } => {
                    self.prompts
                        .borrow_mut()
                        .retain(|prompt| prompt.connection != connection);
                    self.close_connection(connection);
                }
                ServerEvent::Changed => {}
            }
        }
        self.take_opens();
        self.take_requests();
        self.sync();
    }

    /// The connection `connection` closed: each of its requests to save,
    /// waiting or still queued, is dropped and answered [`SAVE_DROPPED`],
    /// and the prompt goes with it.
    fn close_connection(&self, connection: u64) {
        self.view.close_connection(connection);
        let dropped: VecDeque<SaveAsk> = {
            let mut asks = self.save_asks.borrow_mut();
            let (dropped, kept) = std::mem::take(&mut *asks)
                .into_iter()
                .partition(|ask| ask.connection == Some(connection));
            *asks = kept;
            dropped
        };
        if self.save_asks.borrow().is_empty() {
            self.save_ask_hidden.set(false);
        }
        for ask in dropped {
            let _ = ask.reply.send(Err(SAVE_DROPPED.to_owned()));
        }
    }

    /// Why an agent's save in `mode` is refused by the agent folders now;
    /// `None` for copies, which go to the output folder, and for a save in
    /// place of files all inside the agent folders.
    fn agent_folder_refusal(&self, mode: SaveMode) -> Option<String> {
        if mode != SaveMode::InPlace {
            return None;
        }
        let hooks = self.hooks.borrow();
        let paths = (hooks.as_ref()?.pending_paths)();
        in_place_refusal(&folders(&self.settings.get()), &paths)
    }

    /// Runs the edits the tools asked for, in order, and answers each;
    /// adds each request to save to the prompt's queue, or refuses it at
    /// once when it cannot run.
    fn take_requests(&self) {
        for request in self.view.take_requests() {
            let on = self.settings.get().agent_access;
            let hooks = self.hooks.borrow();
            match request {
                AgentRequest::Edit(job) => {
                    // An edit whose tool stopped waiting is never applied:
                    // the agent was told it was not (12.4).
                    if !job.state.take() {
                        continue;
                    }
                    // *Approve save* saves every pending edit: no agent
                    // edit lands while a request waits, so none joins a
                    // save the user is deciding on (12.7).
                    let waiting = !self.save_asks.borrow().is_empty();
                    let answer = match hooks.as_ref() {
                        Some(_) if on && waiting => Err(SAVE_WAITING.to_owned()),
                        Some(hooks) if on => (hooks.edit)(job.tool, job.op),
                        Some(_) => Err(sigiledit_mcp::handler::ACCESS_OFF_MESSAGE.to_owned()),
                        None => Err("SigilEdit cannot edit files for agents here.".to_owned()),
                    };
                    let _ = job.reply.send(answer);
                }
                AgentRequest::Save(job) if self.headless() => {
                    self.save_headless(job, hooks.as_ref(), on);
                }
                AgentRequest::Save(job) => {
                    let folder = self.settings.get().agent_output_folder;
                    let summary = match hooks.as_ref() {
                        Some(_) if self.view.is_closed(job.connection) => {
                            Err(SAVE_DROPPED.to_owned())
                        }
                        None => Err("SigilEdit cannot save for agents here.".to_owned()),
                        Some(_) if !on => {
                            Err(sigiledit_mcp::handler::ACCESS_OFF_MESSAGE.to_owned())
                        }
                        Some(_) if job.mode == SaveMode::Copies && folder.is_none() => Err(
                            "No output folder is set for agents: the user sets one in Tools › \
                             Agent Access (MCP). Nothing was written."
                                .to_owned(),
                        ),
                        Some(hooks) => (hooks.ask_save)().and_then(|summary| match job.mode {
                            SaveMode::InPlace => in_place_refusal(
                                &folders(&self.settings.get()),
                                &(hooks.pending_paths)(),
                            )
                            .map_or(Ok(summary), Err),
                            SaveMode::Copies => Ok(summary),
                        }),
                    };
                    match summary {
                        Ok(summary) => self.save_asks.borrow_mut().push_back(SaveAsk {
                            connection: job.connection,
                            client: job.client,
                            mode: job.mode,
                            folder,
                            summary,
                            reply: job.reply,
                        }),
                        Err(reason) => {
                            let _ = job.reply.send(Err(reason));
                        }
                    }
                }
                AgentRequest::DryRun(job) => {
                    let answer = match hooks.as_ref() {
                        Some(hooks) if on => (hooks.dry_run)(job.spec),
                        Some(_) => Err(sigiledit_mcp::handler::ACCESS_OFF_MESSAGE.to_owned()),
                        None => Err("SigilEdit cannot work out a save for agents here.".to_owned()),
                    };
                    let _ = job.reply.send(answer);
                }
                AgentRequest::Deid(job) => {
                    let answer = match hooks.as_ref() {
                        Some(hooks) if on => (hooks.deid)(job.spec, job.output),
                        Some(_) => Err(sigiledit_mcp::handler::ACCESS_OFF_MESSAGE.to_owned()),
                        None => Err("SigilEdit cannot de-identify for agents here.".to_owned()),
                    };
                    let _ = job.reply.send(answer);
                }
            }
        }
    }

    /// A headless request to save (12.9): never in place, and copies only
    /// into the output folder inside the agent folders; with no one to
    /// review it, copies are written at once, after the run's dry run is
    /// noted for its report when the agent asked for none since its last
    /// write.
    fn save_headless(&self, job: view::SaveJob, hooks: Option<&SessionHooks>, on: bool) {
        let settings = self.settings.get();
        let checked = match hooks {
            Some(_) if self.view.is_closed(job.connection) => Err(SAVE_DROPPED.to_owned()),
            None => Err("SigilEdit cannot save for agents here.".to_owned()),
            Some(_) if !on => Err(sigiledit_mcp::handler::ACCESS_OFF_MESSAGE.to_owned()),
            Some(hooks) => match headless::save_refusal(job.mode, &folders(&settings)) {
                Some(reason) => Err(reason),
                None => (hooks.ask_save)().map(|_| hooks),
            },
        };
        let hooks = match checked {
            Ok(hooks) => hooks,
            Err(reason) => {
                let _ = job.reply.send(Err(reason));
                return;
            }
        };
        if let Some(journal) = self.view.journal()
            && !journal.report().has_dry_run_since_write()
            && let Ok(dry_run) = (hooks.dry_run)(rt_tools::DryRunSpec::default())
        {
            journal.update(|run| run.add_dry_run(dry_run));
        }
        (hooks.save)(SaveMode::Copies, settings.agent_output_folder, job.reply);
    }

    /// *Approve save*: the first request's save runs, and its agent is
    /// answered once it has ended.
    pub fn approve_save(&self) {
        let Some(ask) = self.save_asks.borrow_mut().pop_front() else {
            return;
        };
        self.save_ask_hidden.set(false);
        // The prompt closes before the save runs, so a save that ends at
        // once, and the dialog it may open, meet no prompt.
        self.sync();
        // The user's own edits may have added files while the prompt
        // waited: each is checked again.
        if let Some(refusal) = self.agent_folder_refusal(ask.mode) {
            let _ = ask.reply.send(Err(refusal));
            self.sync();
            return;
        }
        match self.hooks.borrow().as_ref() {
            Some(hooks) => (hooks.save)(ask.mode, ask.folder, ask.reply),
            None => {
                let _ = ask
                    .reply
                    .send(Err("SigilEdit cannot save for agents here.".to_owned()));
            }
        }
        self.sync();
    }

    /// *Deny*, Esc: the first request is answered [`REJECTED`]; nothing is
    /// written and the edits stay pending.
    pub fn deny_save(&self) {
        let Some(ask) = self.save_asks.borrow_mut().pop_front() else {
            return;
        };
        self.save_ask_hidden.set(false);
        let _ = ask.reply.send(Err(REJECTED.to_owned()));
        self.sync();
    }

    /// *Review changes*: hides the prompt and shows pending changes; the
    /// request stays open, and the status bar's *Agent asks to save* shows
    /// the prompt again.
    pub fn review_save(&self) {
        if self.save_asks.borrow().is_empty() {
            return;
        }
        self.save_ask_hidden.set(true);
        if let Some(hooks) = self.hooks.borrow().as_ref() {
            (hooks.review)();
        }
        self.sync();
    }

    /// The status bar's *Agent asks to save*: shows the prompt again.
    pub fn show_save(&self) {
        self.save_ask_hidden.set(false);
        self.sync();
    }

    /// Adds the files read for agents to the workspace, and answers each
    /// tool with its report.
    fn take_opens(&self) {
        for request in self.view.take_opens() {
            let answer = match self.hooks.borrow().as_ref() {
                Some(hooks) if self.settings.get().agent_access => Ok((hooks.open)(request.batch)),
                Some(_) => Err(sigiledit_mcp::handler::ACCESS_OFF_MESSAGE.to_owned()),
                None => Err("SigilEdit cannot open files for agents here.".to_owned()),
            };
            let _ = request.reply.send(answer);
        }
    }

    /// *Allow*: the prompt's client is remembered and its calls answered;
    /// other connections of the same client waiting are allowed too.
    pub fn allow(&self) {
        let Some(prompt) = self.prompts.borrow_mut().pop_front() else {
            return;
        };
        self.settings
            .update(|settings| settings.remember_agent(&prompt.client));
        self.context.update(&self.settings.get());
        let mut same = vec![prompt.connection];
        self.prompts.borrow_mut().retain(|other| {
            let same_client = other.client == prompt.client;
            if same_client {
                same.push(other.connection);
            }
            !same_client
        });
        if let Some(server) = self.server.borrow().as_ref() {
            for connection in same {
                server.decide(connection, true);
            }
        }
        self.sync();
    }

    /// *Deny*, Esc: the prompt's client is refused and its connection
    /// closed; it is asked again when it connects again.
    pub fn deny(&self) {
        let Some(prompt) = self.prompts.borrow_mut().pop_front() else {
            return;
        };
        if let Some(server) = self.server.borrow().as_ref() {
            server.decide(prompt.connection, false);
        }
        self.sync();
    }

    /// Adds `folder` to the agent folders, unless it is listed already or
    /// not absolute.
    pub fn add_folder(&self, folder: PathBuf) {
        let mut listed = folders(&self.settings.get());
        if listed.add(folder).is_ok() {
            self.settings
                .update(|settings| settings.agent_folders = listed.list().to_vec());
        }
        self.context.update(&self.settings.get());
        self.sync();
    }

    /// Removes the agent folder at `index` in the list.
    pub fn remove_folder(&self, index: i32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        self.settings.update(|settings| {
            if index < settings.agent_folders.len() {
                settings.agent_folders.remove(index);
            }
        });
        self.context.update(&self.settings.get());
        self.sync();
    }

    /// Sets the output folder, or clears it with `None`.
    pub fn set_output(&self, folder: Option<PathBuf>) {
        let folder = folder.filter(|folder| folder.is_absolute());
        self.settings
            .update(|settings| settings.agent_output_folder = folder);
        self.context.update(&self.settings.get());
        self.sync();
    }

    /// *Add folder…*: asks for a folder and adds it.
    fn pick_folder(&self) {
        if let Some(folder) = self.picker.pick_agent_folder() {
            self.add_folder(folder);
        }
    }

    /// The panel's *Choose…*: asks for the output folder.
    fn pick_output(&self) {
        if let Some(folder) = self.picker.pick_agent_folder() {
            self.set_output(Some(folder));
        }
    }

    /// Tools › Agent Access (MCP)…: shows the panel.
    fn open_panel(&self) {
        self.sync();
        if let Some(window) = self.window.upgrade() {
            window.set_agent_access_open(true);
        }
    }

    /// Starts listening, unless it does already; keeps why it could not.
    fn start(&self) {
        if self.server.borrow().is_some() {
            return;
        }
        let Some(transport) = self.transport.borrow().clone() else {
            *self.error.borrow_mut() = "SigilEdit cannot listen for agents: this system names \
                                        no folder for its socket."
                .to_owned();
            return;
        };
        let events = self.events.clone();
        let window = self.window.clone();
        let notify = Arc::new(move |event| {
            events.lock().unwrap_or_else(|e| e.into_inner()).push(event);
            // Without a running event loop, as in tests, the test takes
            // the events itself.
            let _ = window.upgrade_in_event_loop(|window| window.invoke_agent_arrived());
        });
        let tools = self.tools.borrow().clone();
        match Server::start(transport.clone(), self.context.clone(), tools, notify) {
            Ok(server) => {
                *self.server.borrow_mut() = Some(server);
                self.error.borrow_mut().clear();
            }
            Err(error) => {
                *self.error.borrow_mut() = format!(
                    "SigilEdit cannot listen for agents at {}: {error}",
                    transport.describe()
                );
            }
        }
    }

    /// Stops listening and closes every connection; whether it was
    /// listening. Prompts waiting are dropped.
    fn stop(&self) -> bool {
        self.error.borrow_mut().clear();
        self.prompts.borrow_mut().clear();
        // Each request to save waiting is dropped: its tool is answered
        // that it ended, before its connection closes.
        self.save_asks.borrow_mut().clear();
        self.save_ask_hidden.set(false);
        self.view.drop_requests();
        let server = self.server.borrow_mut().take();
        match server {
            Some(mut server) => {
                server.stop();
                true
            }
            None => false,
        }
    }

    /// Gives the state to the window: the status bar, the prompt and the
    /// panel.
    pub fn sync(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let settings = self.settings.get();
        window.set_agent_status(self.state().text().into());
        let prompt = self.prompts.borrow().front().cloned();
        window.set_agent_consent_client(
            prompt
                .as_ref()
                .map(|prompt| prompt.client.as_str())
                .unwrap_or_default()
                .into(),
        );
        window.set_agent_consent_open(prompt.is_some());
        let shown: Vec<SharedString> = settings
            .agent_folders
            .iter()
            .map(|folder| folder.display().to_string().into())
            .collect();
        window.set_agent_folders(ModelRc::new(VecModel::from(shown)));
        window.set_agent_output_folder(
            settings
                .agent_output_folder
                .as_ref()
                .map(|folder| folder.display().to_string())
                .unwrap_or_default()
                .into(),
        );
        window.set_agent_access_on(settings.agent_access);
        window.set_agent_access_error(self.error().into());
        window.set_agent_unmasked(self.view.unmasked());
        let asks = self.save_asks.borrow();
        let ask = asks.front();
        let hidden = self.save_ask_hidden.get();
        window.set_agent_save_open(ask.is_some() && !hidden);
        window.set_agent_save_waiting(ask.is_some() && hidden);
        window.set_agent_save_request(ask.map(SaveAsk::request_text).unwrap_or_default().into());
        window.set_agent_save_mode(ask.map(SaveAsk::mode_text).unwrap_or_default().into());
        window.set_agent_save_folder(ask.map(SaveAsk::folder_text).unwrap_or_default().into());
        window.set_agent_save_files(ask.map(SaveAsk::files_text).unwrap_or_default().into());
        let stale: Vec<SharedString> = ask
            .map(|ask| ask.summary.stale.iter().map(SharedString::from).collect())
            .unwrap_or_default();
        window.set_agent_save_stale(ModelRc::new(VecModel::from(stale)));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_support::{FakePicker, SessionDir, exists, find, open_agent_session};
    use crate::ui::ThemeChoice;
    use sigiledit_mcp::protocol::{NO_CONSENT, Request, Response};
    use sigiledit_mcp::transport::memory::MemoryTransport;
    use sigiledit_mcp::transport::{self, Stream};
    use slint::Model as _;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use std::io::{BufReader, Write};
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;

    // @req-12.1 @unit
    #[test]
    fn the_state_follows_access_listening_and_allowed_connections() {
        assert_eq!(AgentState::of(false, false, 0), AgentState::Off);
        assert_eq!(AgentState::of(false, true, 2), AgentState::Off);
        assert_eq!(AgentState::of(true, false, 0), AgentState::Off);
        assert_eq!(AgentState::of(true, true, 0), AgentState::On);
        assert_eq!(AgentState::of(true, true, 1), AgentState::Connected);
        assert_eq!(AgentState::Off.text(), "Agent: off");
        assert_eq!(AgentState::On.text(), "Agent: on");
        assert_eq!(AgentState::Connected.text(), "Agent: connected");
    }

    /// A client on a memory link, its replies read on a thread.
    struct Client {
        requests: Stream,
        replies: mpsc::Receiver<Option<Response>>,
    }

    impl Client {
        fn connect(transport: &dyn Transport) -> Self {
            let (requests, replies) = transport::connect_pair(transport).unwrap();
            let (sender, received) = mpsc::channel();
            std::thread::spawn(move || {
                let mut replies = BufReader::new(replies);
                while let Ok(Some(line)) = transport::read_line(&mut replies) {
                    let _ = sender.send(Response::parse(&line));
                }
                let _ = sender.send(None);
            });
            Self {
                requests,
                replies: received,
            }
        }

        fn send(&mut self, request: Request) {
            writeln!(self.requests, "{}", request.to_line()).unwrap();
        }

        fn reply(&self) -> Option<Response> {
            self.replies.recv_timeout(Duration::from_secs(10)).unwrap()
        }
    }

    fn initialize(client: &str) -> Request {
        Request::call(
            1,
            "initialize",
            serde_json::json!({ "clientInfo": { "name": client } }),
        )
    }

    /// Takes the server's events until `done`, as the event loop would.
    fn wait_for(access: &AgentAccess, done: impl Fn(&AgentAccess) -> bool) {
        for _ in 0..500 {
            access.take_events();
            if done(access) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the server's events did not arrive");
    }

    // @req-12.9 @unit: while a headless run holds the socket, the window
    // cannot listen; once the run ends, the window tries again and listens,
    // so the next agent's bridge reaches it and starts no headless core.
    #[test]
    fn the_window_listens_once_a_headless_run_frees_the_socket() {
        let session = open_agent_session(Rc::default(), SharedSettings::default());
        let access = session.agent();
        let link = MemoryTransport::new();
        access.set_transport(Arc::new(link.clone()));
        let headless_run = link.listen().unwrap();
        access.set_access(true);
        assert!(!access.listening());
        assert!(!access.error().is_empty(), "{}", access.error());

        access.retry_listening();
        assert!(!access.listening(), "the run still holds it");
        drop(headless_run);
        access.retry_listening();
        assert!(access.listening());
        assert!(access.error().is_empty(), "{}", access.error());
        assert_eq!(session.window().get_agent_status(), "Agent: on");

        // With access off, it does not listen again.
        access.set_access(false);
        access.retry_listening();
        assert!(!access.listening());
    }

    // @req-12.1 @unit: the panel turns access on and off; the status bar
    // follows: off, on, connected once an allowed client is connected.
    #[test]
    fn the_switch_starts_and_stops_listening() {
        let session = open_agent_session(Rc::default(), SharedSettings::default());
        let window = session.window();
        let access = session.agent();
        let link = MemoryTransport::new();
        access.set_transport(Arc::new(link.clone()));
        assert_eq!(window.get_agent_status(), "Agent: off");
        assert!(!link.is_listening(), "off by default");

        window.invoke_agent_access_requested();
        assert!(window.get_agent_access_open());
        window.invoke_agent_access_toggled(true);
        assert!(link.is_listening());
        assert_eq!(window.get_agent_status(), "Agent: on");
        assert_eq!(access.state(), AgentState::On);

        let mut client = Client::connect(&link);
        client.send(initialize("Test Agent"));
        assert!(client.reply().unwrap().outcome.is_ok());
        wait_for(&access, |access| !access.prompts().is_empty());
        assert!(window.get_agent_consent_open());
        assert_eq!(window.get_agent_consent_client(), "Test Agent");
        window.invoke_agent_allow();
        // The window shows the state as of the last events taken, so wait
        // for what it shows: the server may count the connection allowed
        // between taking the events and reading the state.
        wait_for(&access, |_| window.get_agent_status() == "Agent: connected");
        assert_eq!(access.state(), AgentState::Connected);
        assert!(!window.get_agent_consent_open());

        window.invoke_agent_access_toggled(false);
        assert!(!link.is_listening());
        assert_eq!(
            client.reply(),
            None,
            "turning access off closes connections"
        );
        assert_eq!(window.get_agent_status(), "Agent: off");
    }

    // @req-12.1 @unit: Allow remembers the client; Deny does not, so it is
    // asked again. Esc denies.
    #[test]
    fn allow_remembers_the_client_and_deny_does_not() {
        let settings = SharedSettings::default();
        let session = open_agent_session(Rc::default(), settings.clone());
        let window = session.window();
        let access = session.agent();
        let link = MemoryTransport::new();
        access.set_transport(Arc::new(link.clone()));
        access.set_access(true);

        let mut denied = Client::connect(&link);
        denied.send(initialize("Other Agent"));
        denied.reply().unwrap();
        wait_for(&access, |access| access.prompts().len() == 1);
        window.invoke_agent_deny();
        assert_eq!(denied.reply(), None, "Deny closes the connection");
        assert!(settings.get().agent_clients.is_empty());

        let mut again = Client::connect(&link);
        again.send(initialize("Other Agent"));
        again.reply().unwrap();
        wait_for(&access, |access| access.prompts().len() == 1);
        // Esc in the prompt denies too.
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        });
        window.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Escape.into(),
        });
        assert_eq!(again.reply(), None, "Esc closes the connection");
        assert!(access.prompts().is_empty());

        let mut allowed = Client::connect(&link);
        allowed.send(initialize("Test Agent"));
        allowed.reply().unwrap();
        wait_for(&access, |access| access.prompts().len() == 1);
        window.invoke_agent_allow();
        assert_eq!(settings.get().agent_clients, ["Test Agent"]);
        // Connecting again: no prompt, and its calls are answered.
        let mut known = Client::connect(&link);
        known.send(initialize("Test Agent"));
        known.reply().unwrap();
        known.send(Request::call(
            2,
            "tools/call",
            serde_json::json!({ "name": "ping" }),
        ));
        assert!(known.reply().unwrap().outcome.is_ok());
        access.take_events();
        assert!(access.prompts().is_empty());
        // A connection that closes while its prompt waits leaves the
        // prompts.
        let mut gone = Client::connect(&link);
        gone.send(initialize("Gone Agent"));
        gone.reply().unwrap();
        wait_for(&access, |access| access.prompts().len() == 1);
        drop(gone);
        wait_for(&access, |access| access.prompts().is_empty());
        assert!(!window.get_agent_consent_open());
        let refused = Response::error(serde_json::Value::Null, NO_CONSENT, "x");
        assert!(refused.outcome.is_err());
    }

    // @req-12.1 @unit: the server reports a close from its reading thread,
    // so the close can come before the ask for a line the client sent just
    // before it hung up. No prompt is left for that connection, and a later
    // connection is still asked about.
    #[test]
    fn a_close_before_its_ask_leaves_no_prompt() {
        let session = open_agent_session(Rc::default(), SharedSettings::default());
        let window = session.window();
        let access = session.agent();
        access.events.lock().unwrap().extend([
            ServerEvent::Closed { connection: 7 },
            ServerEvent::AskConsent {
                connection: 7,
                client: "Gone Agent".to_owned(),
            },
        ]);
        access.take_events();
        assert!(access.prompts().is_empty());
        assert!(!window.get_agent_consent_open());

        access.events.lock().unwrap().push(ServerEvent::AskConsent {
            connection: 8,
            client: "Test Agent".to_owned(),
        });
        access.take_events();
        assert_eq!(access.prompts().len(), 1);
        assert_eq!(window.get_agent_consent_client(), "Test Agent");
    }

    // @req-12.10 @unit: folders are added, listed and removed in the panel
    // and the prompt, and the output folder set and cleared; they limit
    // agents only, so the user still opens a folder outside them.
    #[test]
    fn agent_folders_are_set_in_the_panel_and_never_limit_the_user() {
        let dir = SessionDir::new("agent-folders");
        let inside = dir.path("agent-in");
        std::fs::create_dir_all(&inside).unwrap();
        let picker = Rc::new(FakePicker {
            agent_folder: Some(inside.clone()),
            ..FakePicker::default()
        });
        let settings = SharedSettings::default();
        let session = open_agent_session(picker.clone(), settings.clone());
        let window = session.window();
        window.invoke_agent_add_folder();
        window.invoke_agent_add_folder();
        assert_eq!(
            settings.get().agent_folders,
            std::slice::from_ref(&inside),
            "once"
        );
        let shown: Vec<_> = window.get_agent_folders().iter().collect();
        assert_eq!(shown, [SharedString::from(inside.display().to_string())]);
        window.invoke_agent_choose_output();
        assert_eq!(settings.get().agent_output_folder, Some(inside.clone()));
        assert_eq!(
            window.get_agent_output_folder(),
            inside.display().to_string()
        );
        window.invoke_agent_clear_output();
        assert_eq!(settings.get().agent_output_folder, None);
        window.invoke_agent_remove_folder(0);
        assert!(settings.get().agent_folders.is_empty());
        window.invoke_agent_remove_folder(3);

        // The user opens the session, outside every agent folder.
        session.agent().add_folder(inside);
        session
            .agent()
            .set_transport(Arc::new(MemoryTransport::new()));
        session.agent().set_access(true);
        session.open_paths(vec![dir.path("patient")]);
        assert!(!session.workspace().files().is_empty());
    }

    // @req-12.1 @req-1.12 @req-1.13 @unit: the prompt shows the title, the
    // client's name and the model-provider sentence, and it and the panel
    // fit the 1024 × 700 window in both themes; the status bar's text too.
    #[test]
    fn the_prompt_and_panel_fit_the_minimum_window_in_both_themes() {
        let session = open_agent_session(Rc::default(), SharedSettings::default());
        let window = session.window();
        window.set_agent_folders(ModelRc::new(VecModel::from(vec![
            SharedString::from("/Users/a/DICOM/agent-in"),
            SharedString::from("/Users/a/DICOM/agent-out"),
        ])));
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_agent_access_open(false);
            window.set_agent_consent_client("Test Agent".into());
            window.set_agent_consent_open(true);
            slint::platform::update_timers_and_animations();
            assert!(exists(window, "Allow an agent to connect?"));
            assert_eq!(
                find(window, "Consent subtitle")
                    .accessible_value()
                    .as_deref(),
                Some("Test Agent is connecting through sigiledit-mcp on this computer.")
            );
            assert_eq!(
                find(window, "Consent warning")
                    .accessible_value()
                    .as_deref(),
                Some(CONSENT_WARNING)
            );
            for label in [
                "Allow an agent to connect?",
                "Consent warning",
                "What the agent sees",
                "Edit tags and run RT edits (reviewed in pending changes before saving)",
                "Add folder…",
                "Change later in Tools › Agent Access (MCP).",
                "Deny",
                "Allow",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x >= 0.0 && at.y >= 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
            }
            let dialog = find(window, "Agent consent");
            assert!(dialog.size().width <= 720.0);
            assert!(
                find(window, "Deny").absolute_position().x
                    < find(window, "Allow").absolute_position().x
            );

            window.set_agent_consent_open(false);
            window.invoke_agent_access_requested();
            slint::platform::update_timers_and_animations();
            for label in ["Agent access", "Add folder…", "Done"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
            }
            find(window, "Done").mock_single_click(PointerEventButton::Left);
            assert!(!window.get_agent_access_open());
        }
        let status = find(window, "Agent status");
        assert_eq!(status.accessible_value().as_deref(), Some("Agent: off"));
        assert!(status.absolute_position().x + status.size().width <= 1024.0);

        // The web build shows no agent state, prompt or panel, whatever
        // the window is given.
        window.set_web(true);
        window.set_agent_status("Agent: on".into());
        window.set_agent_consent_open(true);
        window.set_agent_access_open(true);
        slint::platform::update_timers_and_animations();
        assert!(!exists(window, "Agent status"));
        assert!(!exists(window, "Agent consent"));
        assert!(!exists(window, "Agent Access (MCP)"));
    }

    // @req-12.3 @unit: a fresh session masks. Ticking *Show unmasked
    // patient data for this session* opens the warning and unmasks
    // nothing; Cancel leaves it masked; only the warning's confirm
    // unmasks; unticking masks again; turning access off masks again.
    #[test]
    fn unmasking_needs_the_warning_and_ends_with_access() {
        let session = open_agent_session(Rc::default(), SharedSettings::default());
        let window = session.window();
        let access = session.agent();
        access.set_transport(Arc::new(MemoryTransport::new()));
        access.set_access(true);
        assert!(!access.unmasked(), "masked by default");
        assert!(!window.get_agent_unmasked());

        window.invoke_agent_unmask_toggled(true);
        assert!(window.get_agent_unmask_warning_open());
        assert!(!access.unmasked(), "ticking alone unmasks nothing");
        window.invoke_agent_unmask_cancelled();
        assert!(!window.get_agent_unmask_warning_open());
        assert!(!access.unmasked());
        assert!(!window.get_agent_unmasked(), "the box is unticked again");

        window.invoke_agent_unmask_toggled(true);
        window.invoke_agent_unmask_confirmed();
        assert!(access.unmasked());
        assert!(access.view().unmasked());
        assert!(window.get_agent_unmasked());
        assert!(!window.get_agent_unmask_warning_open());

        window.invoke_agent_unmask_toggled(false);
        assert!(!access.unmasked(), "unticking masks again");
        assert!(!window.get_agent_unmask_warning_open());

        window.invoke_agent_unmask_toggled(true);
        window.invoke_agent_unmask_confirmed();
        access.set_access(false);
        assert!(!access.unmasked(), "turning access off masks again");
        assert!(access.view().workspace().files().is_empty());
        access.set_access(true);
        assert!(!access.unmasked());
    }

    // @req-12.3 @unit: Unmasking is per session. The choice is never
    // written to the settings file, so SigilEdit started again on the same
    // settings, agent access still on, masks.
    #[test]
    fn unmasking_does_not_persist_across_a_restart() {
        let dir = SessionDir::empty("agent-restart");
        let path = dir.path("SigilEdit/settings.json");
        let store = || crate::settings::SettingsStore::new(path.clone());
        {
            let session = open_agent_session(Rc::default(), SharedSettings::load(Some(store())));
            let access = session.agent();
            access.set_transport(Arc::new(MemoryTransport::new()));
            access.set_access(true);
            session.window().invoke_agent_unmask_toggled(true);
            session.window().invoke_agent_unmask_confirmed();
            assert!(access.unmasked());
            // A change saved after the unmask still writes no trace of it.
            access.set_output(Some(dir.path("out")));
        }
        let saved = std::fs::read_to_string(&path).expect("the settings are saved");
        assert!(store().load().agent_access);
        assert!(!saved.to_lowercase().contains("unmask"), "{saved}");

        // Started again: access is saved off here only so that the new
        // session does not listen on the user's own socket before the test
        // gives it a memory link; it is turned on again at once.
        let mut settings = store().load();
        settings.agent_access = false;
        store().save(&settings).unwrap();
        let restarted = open_agent_session(Rc::default(), SharedSettings::load(Some(store())));
        let access = restarted.agent();
        access.set_transport(Arc::new(MemoryTransport::new()));
        access.set_access(true);
        assert_eq!(access.state(), AgentState::On);
        assert!(!access.unmasked(), "masked again after a restart");
        assert!(!restarted.window().get_agent_unmasked());
    }

    // @req-12.3 @req-1.12 @req-1.13 @unit: the warning shows its title and
    // what will be sent, over the prompt, and fits the 1024 × 700 window in
    // both themes; the box shows in the prompt and the panel.
    #[test]
    fn the_unmask_warning_fits_the_minimum_window_in_both_themes() {
        let session = open_agent_session(Rc::default(), SharedSettings::default());
        let window = session.window();
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_agent_consent_client("Test Agent".into());
            window.set_agent_consent_open(true);
            slint::platform::update_timers_and_animations();
            let check = find(window, "Show unmasked patient data for this session");
            assert_eq!(check.accessible_checked(), Some(false));
            check.invoke_accessible_default_action();
            slint::platform::update_timers_and_animations();
            assert!(window.get_agent_unmask_warning_open());
            assert!(exists(window, "Unmask warning"));
            assert_eq!(
                find(window, "Unmask warning text")
                    .accessible_value()
                    .as_deref(),
                Some(UNMASK_WARNING)
            );
            for label in ["Unmask warning", "Cancel", "Show unmasked data"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x >= 0.0 && at.y >= 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
            }
            find(window, "Cancel").mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
            assert!(!window.get_agent_unmask_warning_open());
            assert!(!session.agent().unmasked());
            window.set_agent_consent_open(false);

            window.invoke_agent_access_requested();
            slint::platform::update_timers_and_animations();
            find(window, "Show unmasked patient data for this session")
                .invoke_accessible_default_action();
            slint::platform::update_timers_and_animations();
            find(window, "Show unmasked data").mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
            assert!(session.agent().unmasked());
            assert_eq!(
                find(window, "Show unmasked patient data for this session").accessible_checked(),
                Some(true)
            );
            session.agent().request_unmask(false);
            window.set_agent_access_open(false);
        }
        window.set_web(true);
        window.set_agent_unmask_warning_open(true);
        slint::platform::update_timers_and_animations();
        assert!(!exists(window, "Unmask warning"));
    }

    /// A session with agent access on and the synthetic patient open, its
    /// folder an agent folder, so an agent may save it in place; an agent's
    /// edit of Institution Name in its first CT pending, and the path of
    /// that CT.
    fn agent_edited(dir: &SessionDir) -> (crate::Session, PathBuf) {
        let (session, _) = crate::agent::tools::tests::connected(dir);
        session.agent().add_folder(dir.path("patient"));
        let ct = dir.path("patient/ct/ct-001.dcm");
        let id = session
            .workspace()
            .files()
            .iter()
            .find(|open| open.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        session
            .apply_by_tool(
                sigiledit_model::CommandKind::SetValue,
                vec![sigiledit_model::Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(0x0008_0080),
                    "AGENT HOSPITAL",
                )],
                "set_element",
            )
            .unwrap();
        (session, ct)
    }

    /// Asks to save in `mode` on a thread of its own, as `request_save`
    /// does, and takes the request, as the event loop would, until it
    /// waits for the user or is answered.
    fn ask_save(access: &AgentAccess, mode: SaveMode) -> std::thread::JoinHandle<view::SaveAnswer> {
        let view = access.view();
        let before = access.save_asks();
        let asking = std::thread::spawn(move || view.submit_save(None, "Test Agent", mode));
        wait_for(access, |access| {
            access.save_asks() > before || asking.is_finished()
        });
        asking
    }

    // @req-12.7 @unit: a request to save shows the prompt, with the client,
    // the count and the first edit, and the mode. *Review changes* hides it
    // and shows pending changes while the request stays open; the status
    // bar's entry shows it again. *Deny* answers "rejected by user", writes
    // nothing and keeps the edits pending; *Approve save* writes the file
    // and answers what was written.
    #[test]
    fn deny_review_and_approve_answer_the_agent() {
        let dir = SessionDir::new("agent-save-ask");
        let (session, ct) = agent_edited(&dir);
        let window = session.window();
        let access = session.agent();
        let on_disk = std::fs::read(&ct).unwrap();

        let asking = ask_save(&access, SaveMode::InPlace);
        assert_eq!(access.save_asks(), 1);
        assert!(window.get_agent_save_open());
        assert_eq!(
            window.get_agent_save_request(),
            "Test Agent wants to save 1 pending edit: Set Institution Name."
        );
        assert_eq!(window.get_agent_save_mode(), "Mode: save in place");
        assert_eq!(window.get_agent_save_folder(), "");
        assert_eq!(window.get_agent_save_files(), "· 1 file");

        window.set_inspector_collapsed(true);
        window.invoke_agent_save_review();
        assert!(!window.get_agent_save_open());
        assert!(window.get_agent_save_waiting());
        assert!(!window.get_inspector_collapsed(), "pending changes shows");
        assert_eq!(access.save_asks(), 1, "the request stays open");
        assert!(!asking.is_finished());
        window.invoke_agent_save_show();
        assert!(window.get_agent_save_open());
        assert!(!window.get_agent_save_waiting());

        window.invoke_agent_save_deny();
        assert_eq!(asking.join().unwrap(), Err(edit_tools::REJECTED.to_owned()));
        assert_eq!(access.save_asks(), 0);
        assert!(!window.get_agent_save_open());
        assert_eq!(session.workspace().pending().len(), 1, "still pending");
        assert_eq!(std::fs::read(&ct).unwrap(), on_disk, "nothing written");

        let asking = ask_save(&access, SaveMode::InPlace);
        window.invoke_agent_save_approve();
        let saved = asking.join().unwrap().expect("the save is written");
        assert_eq!(saved.mode, SaveMode::InPlace);
        assert_eq!(saved.files_written, 1);
        assert!(session.workspace().pending().is_empty());
        assert!(!window.get_save_open(), "the dialog stays closed");
        let written = std::fs::read(&ct).unwrap();
        assert_ne!(written, on_disk);
        assert!(
            written
                .windows(b"AGENT HOSPITAL".len())
                .any(|w| w == b"AGENT HOSPITAL")
        );
    }

    // @req-12.7 @unit: the prompt is live. While *Review changes* hides it,
    // the user's own edit and undo change its request line, and the prompt
    // shown again says what *Approve save* would save; once nothing is left
    // pending, the agent is told so and the prompt goes.
    #[test]
    fn the_prompt_follows_what_is_pending_while_it_waits() {
        let dir = SessionDir::new("agent-save-live");
        let (session, _) = agent_edited(&dir);
        let window = session.window();
        let access = session.agent();
        let id = session.workspace().pending()[0].changes[0].file();

        let asking = ask_save(&access, SaveMode::InPlace);
        window.invoke_agent_save_review();
        session
            .apply(
                sigiledit_model::CommandKind::SetValue,
                vec![sigiledit_model::Edit::set_value(
                    id,
                    sigiledit_model::ElementPath::top(0x0008_0080),
                    "USER HOSPITAL",
                )],
                sigiledit_model::Source::User,
            )
            .unwrap();
        assert_eq!(
            access.save_ask_text().as_deref(),
            Some("Test Agent wants to save 2 pending edits: Set Institution Name and 1 more.")
        );
        window.invoke_agent_save_show();
        assert_eq!(
            window.get_agent_save_request(),
            "Test Agent wants to save 2 pending edits: Set Institution Name and 1 more."
        );
        assert_eq!(window.get_agent_save_files(), "· 1 file");

        window.invoke_agent_save_review();
        assert!(session.undo());
        assert_eq!(
            access.save_ask_text().as_deref(),
            Some("Test Agent wants to save 1 pending edit: Set Institution Name.")
        );
        assert!(!asking.is_finished(), "the request stays open");

        assert!(session.undo());
        assert_eq!(asking.join().unwrap(), Err(NOTHING_PENDING.to_owned()));
        assert_eq!(access.save_asks(), 0);
        assert!(!window.get_agent_save_open());
        assert!(!window.get_agent_save_waiting());
    }

    // @req-12.7 @unit: with nothing pending, or copies asked for with no
    // output folder, the request is refused at once and no prompt shows;
    // copies show the output folder. Requests wait in order, and turning
    // agent access off ends each, unanswered.
    #[test]
    fn requests_that_cannot_run_are_refused_and_access_off_ends_the_rest() {
        let dir = SessionDir::new("agent-save-refused");
        let (session, _) = crate::agent::tools::tests::connected(&dir);
        let access = session.agent();
        let refused = ask_save(&access, SaveMode::InPlace).join().unwrap();
        assert!(refused.unwrap_err().contains("Nothing is pending"));
        drop(session);

        let (session, _) = agent_edited(&dir);
        let access = session.agent();
        let window = session.window();
        let refused = ask_save(&access, SaveMode::Copies).join().unwrap();
        assert!(refused.unwrap_err().contains("No output folder"));
        assert!(!window.get_agent_save_open());

        let out = dir.path("agent-out");
        std::fs::create_dir_all(&out).unwrap();
        access.set_output(Some(out.clone()));
        let first = ask_save(&access, SaveMode::Copies);
        let second = ask_save(&access, SaveMode::InPlace);
        assert_eq!(access.save_asks(), 2);
        assert_eq!(window.get_agent_save_mode(), "Mode: write copies to");
        assert_eq!(window.get_agent_save_folder(), out.display().to_string());
        access.set_access(false);
        assert_eq!(first.join().unwrap(), Err(view::SAVE_DROPPED.to_owned()));
        assert_eq!(second.join().unwrap(), Err(view::SAVE_DROPPED.to_owned()));
        assert_eq!(access.save_asks(), 0);
        assert!(!window.get_agent_save_open());
        assert_eq!(session.workspace().pending().len(), 1);
    }

    // @req-12.4 @unit: an edit whose tool stopped waiting is cancelled:
    // the UI thread, taking it late, never applies it, so an agent that
    // retries does not make it twice.
    #[test]
    fn an_edit_that_timed_out_is_never_applied() {
        let dir = SessionDir::new("agent-edit-late");
        let (session, _) = crate::agent::tools::tests::connected(&dir);
        let access = session.agent();
        let id = session
            .workspace()
            .files()
            .iter()
            .find(|open| open.location.file_name() == "ct-001.dcm")
            .unwrap()
            .id;
        let op = EditOp::Set {
            file: id,
            path: "(0008,0080)".to_owned(),
            value: "LATE HOSPITAL".to_owned(),
        };
        // No event is taken while the tool waits, as when the UI thread is
        // busy.
        let answer = access
            .view()
            .submit_edit_within("set_element", op, Duration::from_millis(50));
        assert_eq!(answer, Err(view::EDIT_LATE.to_owned()));
        access.take_events();
        assert!(session.workspace().pending().is_empty(), "never applied");
    }

    // @req-12.7 @unit: a request to save whose connection closes is
    // dropped: the prompt goes, its agent's call ends, and Approve save
    // then writes nothing.
    #[test]
    fn a_save_request_ends_with_its_connection() {
        let dir = SessionDir::new("agent-save-closed");
        let (session, ct) = agent_edited(&dir);
        let window = session.window();
        let access = session.agent();
        let link = MemoryTransport::new();
        access.set_transport(Arc::new(link.clone()));
        let on_disk = std::fs::read(&ct).unwrap();

        let mut client = Client::connect(&link);
        client.send(initialize("Test Agent"));
        client.reply().unwrap();
        wait_for(&access, |access| access.prompts().len() == 1);
        window.invoke_agent_allow();
        client.send(Request::call(
            2,
            "tools/call",
            serde_json::json!({ "name": "request_save", "arguments": { "mode": "in_place" } }),
        ));
        wait_for(&access, |access| access.save_asks() == 1);
        assert!(window.get_agent_save_open());

        drop(client);
        wait_for(&access, |access| access.save_asks() == 0);
        assert!(!window.get_agent_save_open(), "the prompt goes");
        assert!(!window.get_agent_save_waiting());
        window.invoke_agent_save_approve();
        assert_eq!(std::fs::read(&ct).unwrap(), on_disk, "nothing written");
        assert_eq!(session.workspace().pending().len(), 1, "still pending");

        // A request queued by a connection already closed never shows.
        access.view().close_connection(99);
        let view = access.view();
        let asking =
            std::thread::spawn(move || view.submit_save(Some(99), "Test Agent", SaveMode::InPlace));
        wait_for(&access, |_| asking.is_finished());
        assert_eq!(asking.join().unwrap(), Err(view::SAVE_DROPPED.to_owned()));
        assert_eq!(access.save_asks(), 0);
    }

    // @req-12.10 @req-12.7 @unit: an agent's save in place is refused while
    // a pending file lies outside the agent folders: no prompt, nothing
    // written, and the refusal names the rule and suggests copies. It is
    // checked again at Approve save. The user's own save is not checked.
    #[test]
    fn an_in_place_save_outside_the_agent_folders_is_refused() {
        let dir = SessionDir::new("agent-save-outside");
        let (session, ct) = agent_edited(&dir);
        let window = session.window();
        let access = session.agent();
        access.remove_folder(0);
        let on_disk = std::fs::read(&ct).unwrap();

        let refused = ask_save(&access, SaveMode::InPlace)
            .join()
            .unwrap()
            .unwrap_err();
        assert!(refused.contains("outside the agent folders"), "{refused}");
        assert!(refused.contains("12.10"), "{refused}");
        assert!(refused.contains("copies"), "{refused}");
        assert!(
            refused.contains(&dir.shown("patient/ct/ct-001.dcm")),
            "{refused}"
        );
        assert!(!window.get_agent_save_open(), "no prompt");
        assert_eq!(std::fs::read(&ct).unwrap(), on_disk, "nothing written");

        // Inside an agent folder, the prompt shows; with the folder taken
        // away before the user approves, Approve save is refused too.
        access.add_folder(dir.path("patient"));
        let asking = ask_save(&access, SaveMode::InPlace);
        assert_eq!(access.save_asks(), 1);
        access.remove_folder(0);
        window.invoke_agent_save_approve();
        let refused = asking.join().unwrap().unwrap_err();
        assert!(refused.contains("outside the agent folders"), "{refused}");
        assert_eq!(std::fs::read(&ct).unwrap(), on_disk, "nothing written");
        assert_eq!(session.workspace().pending().len(), 1);

        // The check itself: inside, nothing to say; outside, the first file
        // and how many more.
        let inside = AgentFolders::from_parts([dir.path("patient")], None);
        assert_eq!(in_place_refusal(&inside, std::slice::from_ref(&ct)), None);
        let none = AgentFolders::default();
        let two = [ct.clone(), dir.path("patient/ct/ct-002.dcm")];
        assert!(
            in_place_refusal(&none, &two)
                .unwrap()
                .contains("and 1 other file")
        );
    }

    // @req-12.7 @req-1.12 @req-1.13 @unit: the prompt shows its title, the
    // request and mode lines and a stale-dose warning, and fits the 1024 ×
    // 700 window in both themes, with Deny, Review changes and Approve save
    // in that order; the status bar's entry fits too. The web build shows
    // neither.
    #[test]
    fn the_save_prompt_fits_the_minimum_window_in_both_themes() {
        let session = open_agent_session(Rc::default(), SharedSettings::default());
        let window = session.window();
        window.set_agent_save_request(
            "Test Agent wants to save 3 pending edits: Set Gantry Angle and 2 more.".into(),
        );
        window.set_agent_save_mode("Mode: write copies to".into());
        window.set_agent_save_folder(
            Path::new("Users")
                .join("a")
                .join("DICOM")
                .join("agent-out")
                .display()
                .to_string()
                .into(),
        );
        window.set_agent_save_files("· 2 files".into());
        window.set_agent_save_stale(ModelRc::new(VecModel::from(vec![SharedString::from(
            sigiledit_save::stale_note("Plan dose"),
        )])));
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.set_agent_save_waiting(false);
            window.set_agent_save_open(true);
            slint::platform::update_timers_and_animations();
            assert_eq!(
                find(window, "Save mode").accessible_value().as_deref(),
                Some(
                    format!(
                        "Mode: write copies to {} · 2 files",
                        window.get_agent_save_folder()
                    )
                    .as_str()
                )
            );
            for label in [
                "Agent asks to save",
                "Save request",
                "Save mode",
                "Stale dose warning",
                "Deny",
                "Review changes",
                "Approve save",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x >= 0.0 && at.y >= 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
            }
            let x = |label| find(window, label).absolute_position().x;
            assert!(x("Deny") < x("Review changes"));
            assert!(x("Review changes") < x("Approve save"));

            window.set_agent_save_open(false);
            window.set_agent_save_waiting(true);
            slint::platform::update_timers_and_animations();
            let entry = find(window, "Agent asks to save");
            assert!(entry.absolute_position().x + entry.size().width <= 1024.0);
            assert!(!exists(window, "Approve save"));
        }
        window.set_web(true);
        window.set_agent_save_open(true);
        slint::platform::update_timers_and_animations();
        assert!(!exists(window, "Agent asks to save"));
        assert!(!exists(window, "Approve save"));
    }

    /// The unmask warning's text.
    const UNMASK_WARNING: &str = "Patient names, IDs, birth dates and the other identifying \
        values of PS3.15 Annex E will be returned to the agent unmasked, and the agent sends \
        what it reads to its model provider, which may be a cloud service.";

    /// The prompt's warning, as the design page words it.
    pub(crate) const CONSENT_WARNING: &str = "Tag values the agent reads are sent to its model \
        provider, which may be a cloud service. SigilEdit itself sends nothing.";
}
