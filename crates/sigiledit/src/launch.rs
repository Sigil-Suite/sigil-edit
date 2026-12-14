// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Start-up (1.20): the "Not for clinical use" statement when the user has
//! not accepted it for this major version, and the workspace once they have.
//!
//! Accepting stores the major version in the settings file and opens the
//! workspace. Quit, or closing the statement's window, ends the app and
//! writes nothing. Once accepted, the statement is not created at all.
//!
//! Paths to open given at start, such as on the command line, open in the
//! workspace once it is open: at once, or after Accept and continue.
//!
//! With a recovery store, the workspace autosaves pending edits to it, and
//! once the workspace shows, a save a crash interrupted is first finished
//! or rolled back and reported in *Interrupted save* (9.6), and then
//! *Recover unsaved edits* offers the edits a crash left there (9.7).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::{CloseRequestResponse, ComponentHandle, PlatformError};

use crate::recovery::RecoveryStore;
use crate::session::{Opener, Session};
use crate::settings::{SettingsStore, SharedSettings};
use crate::statement::{self, HEADING, STATEMENT_TEXT};
use crate::theme;
use crate::ui::{AppWindow, StatementWindow, SystemScheme, Tokens};

/// The windows of one start of the app. Keep it alive for as long as the
/// event loop runs.
pub struct Launch {
    statement: Option<StatementWindow>,
    workspace: Rc<RefCell<Option<Session>>>,
    /// Paths to open once the workspace is open.
    waiting: Rc<RefCell<Vec<PathBuf>>>,
    /// Told once the workspace's window has shown.
    workspace_shown: Rc<RefCell<WorkspaceShown>>,
    /// Why the workspace could not open after Accept and continue, if it
    /// could not: the app then quits, and the start has failed.
    failure: Rc<RefCell<Option<PlatformError>>>,
    // Reads the operating system's theme for the statement; it must live as
    // long as the statement does.
    _scheme: Option<SystemScheme>,
}

impl Launch {
    /// The first-launch statement, if it was needed.
    pub fn statement(&self) -> Option<&StatementWindow> {
        self.statement.as_ref()
    }

    /// The workspace, once it is open: at once when the statement was
    /// already accepted, otherwise after Accept and continue.
    pub fn workspace(&self) -> Option<AppWindow> {
        self.workspace
            .borrow()
            .as_ref()
            .map(|session| session.window().clone_strong())
    }

    /// Why the workspace could not open after Accept and continue, which
    /// ended the event loop, if it could not: taken, so asked once. A start
    /// that ends so has failed, though its event loop ended without an
    /// error.
    pub fn take_failure(&self) -> Option<PlatformError> {
        self.failure.borrow_mut().take()
    }

    /// The workspace's session, once it is open.
    pub fn session(&self) -> std::cell::Ref<'_, Option<Session>> {
        self.workspace.borrow()
    }

    /// Opens `paths` in the workspace: at once when it is open, otherwise
    /// once the user accepts the statement. An empty list does nothing.
    pub fn open_paths(&self, paths: Vec<PathBuf>) {
        if let Some(session) = self.workspace.borrow().as_ref() {
            session.open_paths(paths);
        } else {
            self.waiting.borrow_mut().extend(paths);
        }
    }

    /// Calls `then` once the workspace's window has shown: when [`show`]
    /// shows it, or when the user accepts the statement; at once if it has
    /// shown already. The windows' renderer makes its surface for each
    /// window as it shows, so a start that shows the statement first has
    /// not made the workspace's until then.
    ///
    /// [`show`]: Self::show
    pub fn when_workspace_shows(&self, then: impl FnOnce() + 'static) {
        let mut shown = self.workspace_shown.borrow_mut();
        match &mut *shown {
            WorkspaceShown::Waiting(waiting) => *waiting = Some(Box::new(then)),
            WorkspaceShown::Shown => {
                drop(shown);
                then();
            }
        }
    }

    /// Shows the workspace if it is open, and the statement otherwise. Once
    /// the workspace shows, it recovers a save that was interrupted, then
    /// offers any edits left in the recovery file.
    pub fn show(&self) -> Result<(), PlatformError> {
        if let Some(workspace) = self.workspace() {
            workspace.show()?;
            if let Some(session) = self.workspace.borrow().as_ref() {
                session.recover_at_launch();
            }
            WorkspaceShown::tell(&self.workspace_shown);
            Ok(())
        } else if let Some(statement) = &self.statement {
            statement.show()
        } else {
            Ok(())
        }
    }
}

/// Whether the workspace's window has shown, and, until it has, what to
/// call when it does.
enum WorkspaceShown {
    Waiting(Option<Box<dyn FnOnce()>>),
    Shown,
}

impl WorkspaceShown {
    /// Notes that the workspace has shown, and calls what was waiting for
    /// it, the first time.
    fn tell(shown: &RefCell<WorkspaceShown>) {
        let waiting = std::mem::replace(&mut *shown.borrow_mut(), WorkspaceShown::Shown);
        if let WorkspaceShown::Waiting(Some(then)) = waiting {
            then();
        }
    }
}

/// Starts the app on the settings from `store`. When the user has accepted
/// the statement for this major version, only the workspace is created;
/// otherwise only the statement, and the workspace when they accept it.
/// Without a store, nothing is remembered and the statement shows every time.
/// With `recovery`, pending edits are autosaved there and a crash's are
/// offered back; without it, nothing is autosaved.
pub fn launch(
    store: Option<SettingsStore>,
    recovery: Option<RecoveryStore>,
) -> Result<Launch, PlatformError> {
    launch_with(store, Opener::default(), recovery)
}

/// [`launch`], with `opener` saying how the workspace asks what to open and
/// where it reads files.
pub fn launch_with(
    store: Option<SettingsStore>,
    opener: Opener,
    recovery: Option<RecoveryStore>,
) -> Result<Launch, PlatformError> {
    launch_building(store, opener, move |settings, opener| {
        let session = crate::build_session(settings, opener)?;
        if let Some(recovery) = &recovery {
            session.enable_recovery(recovery.clone());
        }
        Ok(session)
    })
}

/// [`launch_with`], with `build` making the workspace's session: the tests
/// give one that fails.
fn launch_building(
    store: Option<SettingsStore>,
    opener: Opener,
    build: impl Fn(SharedSettings, Opener) -> Result<Session, PlatformError> + 'static,
) -> Result<Launch, PlatformError> {
    let settings = SharedSettings::load(store);
    let workspace = Rc::new(RefCell::new(None));
    let waiting = Rc::new(RefCell::new(Vec::new()));
    let workspace_shown = Rc::new(RefCell::new(WorkspaceShown::Waiting(None)));
    let failure = Rc::new(RefCell::new(None));

    if !statement::needs_statement(settings.get().accepted_major, statement::current_major()) {
        *workspace.borrow_mut() = Some(build(settings, opener)?);
        return Ok(Launch {
            statement: None,
            workspace,
            waiting,
            workspace_shown,
            failure,
            _scheme: None,
        });
    }

    let window = StatementWindow::new()?;
    window.set_heading(HEADING.into());
    window.set_statement_text(STATEMENT_TEXT.into());
    let scheme = connect_theme(&window, &settings)?;

    // The statement's *Instructions for Use* link (story 1052).
    let links = opener.links.clone();
    window.on_ifu_requested(move || crate::ifu::open(links.as_ref()));

    let weak = window.as_weak();
    let opened = workspace.clone();
    let to_open = waiting.clone();
    let told = workspace_shown.clone();
    let failed = failure.clone();
    window.on_accept(move || {
        let Some(window) = weak.upgrade() else {
            return;
        };
        settings.update(|settings| settings.accepted_major = Some(statement::current_major()));
        // In the browser each window draws on a canvas of its own.
        #[cfg(target_arch = "wasm32")]
        crate::web::new_canvas_for_next_window();
        let shown = build(settings.clone(), opener.clone()).and_then(|session| {
            session.window().show()?;
            Ok(session)
        });
        match shown {
            Ok(session) => {
                // An interrupted save is recovered before anything opens,
                // so that a file half-way through a save is never loaded as
                // it was left.
                session.recover_at_launch();
                session.open_paths(std::mem::take(&mut *to_open.borrow_mut()));
                *opened.borrow_mut() = Some(session);
                // Hidden only now that the workspace shows, so the event loop
                // never runs out of windows.
                let _ = window.hide();
                WorkspaceShown::tell(&told);
            }
            Err(error) => {
                eprintln!("SigilEdit could not open its workspace: {error}");
                *failed.borrow_mut() = Some(error);
                quit(&window);
            }
        }
    });

    let weak = window.as_weak();
    window.on_quit(move || {
        if let Some(window) = weak.upgrade() {
            quit(&window);
        }
    });

    // Closing the window acts like Quit.
    window.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });

    Ok(Launch {
        statement: Some(window),
        workspace,
        waiting,
        workspace_shown,
        failure,
        _scheme: Some(scheme),
    })
}

/// Hides the statement and ends the event loop, writing nothing.
fn quit(window: &StatementWindow) {
    let _ = window.hide();
    // Without a running event loop, as in tests, there is nothing to end.
    let _ = slint::quit_event_loop();
}

/// Draws the statement in the theme from `settings` (1.12), following the
/// operating system's theme live for Match System. Returns the component
/// that reads the operating system's theme, to keep alive with the window.
fn connect_theme(
    window: &StatementWindow,
    settings: &SharedSettings,
) -> Result<SystemScheme, PlatformError> {
    let choice = settings.get().theme;
    let scheme = SystemScheme::new()?;
    theme::apply(
        &window.global::<Tokens>(),
        theme::resolve(choice, scheme.get_dark()),
    );
    let weak = window.as_weak();
    scheme.on_dark_changed(move |dark| {
        if let Some(window) = weak.upgrade() {
            theme::apply(&window.global::<Tokens>(), theme::resolve(choice, dark));
        }
    });
    Ok(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::FILE_NAME;
    use i_slint_backend_testing::ElementHandle;
    use slint::LogicalSize;
    use slint::platform::{PointerEventButton, WindowEvent};
    use std::cell::Cell;
    use std::path::PathBuf;

    thread_local! {
        static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
    }

    const CHECK_LABEL: &str = "I understand that SigilEdit is not for clinical use.";

    /// A settings store in a new, empty folder for one test, removed when
    /// dropped.
    struct TempStore(SettingsStore, PathBuf);

    impl TempStore {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("sigiledit-launch-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(SettingsStore::new(dir.join(FILE_NAME)), dir)
        }

        fn with_file(test: &str, contents: &str) -> Self {
            let store = Self::new(test);
            std::fs::write(store.0.path(), contents).unwrap();
            store
        }
    }

    impl Drop for TempStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    /// Launches headless on `store` at `width` × `height`, and shows what
    /// the launch shows.
    fn start(store: &TempStore, width: f32, height: f32) -> Launch {
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let launch = launch(Some(store.0.clone()), None).expect("the app launches");
        if let Some(statement) = launch.statement() {
            statement.window().set_size(LogicalSize::new(width, height));
        }
        launch.show().expect("the first window shows");
        launch
    }

    fn statement(launch: &Launch) -> StatementWindow {
        launch
            .statement()
            .expect("the statement window")
            .clone_strong()
    }

    fn find(window: &StatementWindow, label: &str) -> ElementHandle {
        ElementHandle::find_by_accessible_label(window, label)
            .next()
            .unwrap_or_else(|| panic!("an element labelled {label:?}"))
    }

    fn checkbox(window: &StatementWindow) -> ElementHandle {
        ElementHandle::find_by_accessible_label(window, CHECK_LABEL)
            .find(|element| element.accessible_checkable() == Some(true))
            .expect("the checkbox")
    }

    fn accept_button(window: &StatementWindow) -> ElementHandle {
        find(window, "Accept and continue")
    }

    fn tick_and_accept(launch: &Launch) {
        let window = statement(launch);
        checkbox(&window).invoke_accessible_default_action();
        accept_button(&window).invoke_accessible_default_action();
    }

    // Fourth review of PR 449: what waits for the workspace's window is
    // called once it shows, not when the statement's does, as Skia's
    // confirmation must count from the workspace's surface.
    #[test]
    fn what_waits_for_the_workspace_is_called_once_it_shows() {
        let store = TempStore::new("workspace-shown");
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let launch = launch(Some(store.0.clone()), None).expect("the app launches");
        let calls = Rc::new(std::cell::Cell::new(0));
        let counting = calls.clone();
        launch.when_workspace_shows(move || counting.set(counting.get() + 1));
        launch.show().expect("the statement shows");
        assert_eq!(calls.get(), 0, "the statement only");
        tick_and_accept(&launch);
        assert!(launch.workspace().is_some());
        assert_eq!(calls.get(), 1, "once the workspace shows");
        // A later start, the statement accepted: at once, and once.
        drop(launch);
        let launch = super::launch(Some(store.0.clone()), None).expect("the app launches");
        assert!(launch.statement().is_none());
        let counting = calls.clone();
        launch.when_workspace_shows(move || counting.set(counting.get() + 1));
        assert_eq!(calls.get(), 1, "not before it shows");
        launch.show().expect("the workspace shows");
        launch.show().expect("again");
        assert_eq!(calls.get(), 2);
        let counting = calls.clone();
        launch.when_workspace_shows(move || counting.set(counting.get() + 1));
        assert_eq!(calls.get(), 3, "at once, once it has shown");
    }

    // Fifth review of PR 449: a workspace that cannot open after Accept
    // and continue quits the app, and the start has failed: it keeps why,
    // so the start does not end as a clean exit, which would confirm the
    // renderer it chose.
    #[test]
    fn a_workspace_that_cannot_open_after_accepting_fails_the_start() {
        let store = TempStore::new("workspace-fails");
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let launch = launch_building(Some(store.0.clone()), Opener::default(), |_, _| {
            Err(PlatformError::Other("no surface".into()))
        })
        .expect("the app launches");
        let shown = Rc::new(std::cell::Cell::new(false));
        let told = shown.clone();
        launch.when_workspace_shows(move || told.set(true));
        launch.show().expect("the statement shows");
        assert!(launch.take_failure().is_none(), "not before Accept");
        tick_and_accept(&launch);
        assert!(launch.workspace().is_none());
        assert!(!shown.get(), "no workspace has shown");
        assert!(!statement(&launch).window().is_visible(), "quit");
        let failure = launch.take_failure().expect("the start failed");
        assert!(failure.to_string().contains("no surface"), "{failure}");
        assert!(launch.take_failure().is_none(), "taken");
    }

    #[test]
    fn no_acceptance_shows_the_statement_only() {
        let store = TempStore::new("no-acceptance");
        let launch = start(&store, 1024.0, 700.0);
        let window = statement(&launch);
        assert!(window.window().is_visible());
        assert!(
            ElementHandle::find_by_accessible_label(&window, STATEMENT_TEXT)
                .next()
                .is_some()
        );
        assert!(launch.workspace().is_none());
        assert!(!store.0.path().exists());
    }

    #[test]
    fn accept_is_disabled_until_ticked() {
        let store = TempStore::new("accept-disabled");
        let launch = start(&store, 1024.0, 700.0);
        let window = statement(&launch);
        let accept = accept_button(&window);
        let check = checkbox(&window);

        assert_eq!(check.accessible_checked(), Some(false));
        assert_eq!(accept.accessible_enabled(), Some(false));
        accept.invoke_accessible_default_action();
        accept.mock_single_click(PointerEventButton::Left);
        assert!(launch.workspace().is_none());
        assert!(window.window().is_visible());
        assert!(!store.0.path().exists());

        check.invoke_accessible_default_action();
        assert_eq!(check.accessible_checked(), Some(true));
        assert_eq!(accept.accessible_enabled(), Some(true));
        check.invoke_accessible_default_action();
        assert_eq!(accept.accessible_enabled(), Some(false));
        check.mock_single_click(PointerEventButton::Left);
        assert_eq!(check.accessible_checked(), Some(true));
        assert_eq!(accept.accessible_enabled(), Some(true));

        accept.invoke_accessible_default_action();
        let workspace = launch.workspace().expect("the workspace opens");
        assert!(workspace.window().is_visible());
        assert!(!window.window().is_visible());
        assert_eq!(
            store.0.load().accepted_major,
            Some(statement::current_major())
        );
    }

    #[test]
    fn quit_hides_the_statement_and_writes_nothing() {
        let store = TempStore::new("quit");
        let launch = start(&store, 1024.0, 700.0);
        let window = statement(&launch);
        find(&window, "Quit").invoke_accessible_default_action();
        assert!(!window.window().is_visible());
        assert!(launch.workspace().is_none());
        assert!(!store.0.path().exists());

        let again = start(&store, 1024.0, 700.0);
        assert!(again.statement().is_some());
        assert!(again.workspace().is_none());
    }

    #[test]
    fn quit_after_ticking_writes_nothing() {
        let store = TempStore::new("quit-ticked");
        let launch = start(&store, 1024.0, 700.0);
        let window = statement(&launch);
        checkbox(&window).invoke_accessible_default_action();
        find(&window, "Quit").mock_single_click(PointerEventButton::Left);
        assert!(!window.window().is_visible());
        assert!(launch.workspace().is_none());
        assert!(!store.0.path().exists());
    }

    #[test]
    fn closing_the_statement_acts_like_quit() {
        let store = TempStore::new("close");
        let launch = start(&store, 1024.0, 700.0);
        let window = statement(&launch);
        window.window().dispatch_event(WindowEvent::CloseRequested);
        assert!(!window.window().is_visible());
        assert!(launch.workspace().is_none());
        assert!(!store.0.path().exists());

        let again = start(&store, 1024.0, 700.0);
        assert!(again.statement().is_some());
    }

    #[test]
    fn accepted_same_major_opens_the_workspace() {
        let store = TempStore::with_file(
            "accepted",
            &format!(r#"{{ "accepted_major": {} }}"#, statement::current_major()),
        );
        let before = std::fs::read_to_string(store.0.path()).unwrap();
        let launch = start(&store, 1024.0, 700.0);
        assert!(launch.statement().is_none());
        let workspace = launch.workspace().expect("the workspace opens");
        assert!(workspace.window().is_visible());
        assert_eq!(std::fs::read_to_string(store.0.path()).unwrap(), before);
    }

    #[test]
    fn older_major_shows_the_statement_again() {
        // This build's major is the oldest a file can hold while it is 0, so
        // the rule is checked directly, and at start-up with a value that is
        // no major version at all.
        let current = statement::current_major();
        assert!(statement::needs_statement(Some(current), current + 1));
        assert!(!statement::needs_statement(Some(current + 1), current));

        let store = TempStore::with_file("older", r#"{ "accepted_major": "old" }"#);
        let launch = start(&store, 1024.0, 700.0);
        assert!(launch.statement().is_some());
        assert!(launch.workspace().is_none());
    }

    #[test]
    fn accepting_keeps_the_other_settings() {
        let store = TempStore::with_file(
            "accept-keeps",
            r#"{ "theme": "dark", "patient_width": 300.0, "future_setting": 7 }"#,
        );
        let launch = start(&store, 1024.0, 700.0);
        tick_and_accept(&launch);
        let saved = store.0.load();
        assert_eq!(saved.accepted_major, Some(statement::current_major()));
        assert_eq!(saved.theme, crate::theme::ThemeChoice::Dark);
        assert_eq!(saved.patient_width, 300.0);
        assert_eq!(saved.unknown["future_setting"], 7);
    }

    #[test]
    fn layout_saves_after_accepting_keep_the_acceptance() {
        let store = TempStore::new("layout-after-accept");
        let launch = start(&store, 1024.0, 700.0);
        tick_and_accept(&launch);
        let workspace = launch.workspace().expect("the workspace opens");
        workspace.window().set_size(LogicalSize::new(1440.0, 900.0));
        ElementHandle::find_by_accessible_label(&workspace, "Collapse patient panel")
            .next()
            .expect("the collapse button")
            .invoke_accessible_default_action();

        let saved = store.0.load();
        assert!(saved.patient_collapsed);
        assert_eq!(saved.accepted_major, Some(statement::current_major()));
    }

    #[test]
    fn statement_window_follows_the_theme() {
        for (theme, dark) in [("dark", true), ("light", false)] {
            let store = TempStore::with_file(
                &format!("theme-{theme}"),
                &format!(r#"{{ "theme": "{theme}" }}"#),
            );
            let launch = start(&store, 1024.0, 700.0);
            assert_eq!(
                statement(&launch).global::<Tokens>().get_dark(),
                dark,
                "{theme}"
            );
        }
    }

    #[test]
    fn statement_fits_the_minimum_window() {
        let store = TempStore::new("minimum-window");
        let launch = start(&store, 1024.0, 700.0);
        let window = statement(&launch);
        for label in [
            "Not for clinical use",
            CHECK_LABEL,
            "Quit",
            "Accept and continue",
        ] {
            let element = ElementHandle::find_by_accessible_label(&window, label)
                .next()
                .unwrap_or_else(|| panic!("{label}"));
            let (at, size) = (element.absolute_position(), element.size());
            assert!(size.width > 0.0 && size.height > 0.0, "{label}");
            assert!(at.x >= 0.0 && at.y >= 0.0, "{label} at {at:?}");
            assert!(at.x + size.width <= 1024.0, "{label}");
            assert!(at.y + size.height <= 700.0, "{label}");
        }
        let dialog = find(&window, "Not for clinical use");
        assert!(dialog.size().width <= 560.0);
    }

    // Story 1052: the first-launch statement links to the Instructions for
    // Use, which open through the launch's link opener, before the
    // statement is accepted.
    #[test]
    fn the_statement_links_to_the_instructions_for_use() {
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let store = TempStore::new("statement-ifu");
        let links = Rc::new(crate::test_support::FakeLinks::default());
        let opener = Opener {
            picker: Rc::new(crate::session::NoPicker),
            loader: crate::session::Loader::Inline,
            links: links.clone(),
            disk: Rc::new(crate::disk::StdDisk),
        };
        let launch = launch_with(Some(store.0.clone()), opener, None).expect("the app launches");
        launch.show().expect("the statement shows");
        let window = statement(&launch);
        find(&window, crate::ifu::IFU_TITLE).invoke_accessible_default_action();
        let opened = links.opened.borrow().clone();
        assert_eq!(opened.len(), 1);
        let ifu_file = if cfg!(target_arch = "wasm32") {
            crate::ifu::WEB_IFU_FILE.to_owned()
        } else {
            crate::ifu::file_name()
        };
        assert!(opened[0].ends_with(&ifu_file), "{opened:?}");
        #[cfg(not(target_arch = "wasm32"))]
        let _ = std::fs::remove_dir_all(crate::ifu::folder());
        assert!(
            launch.workspace().is_none(),
            "the statement is not accepted"
        );
    }

    /// Launches headless on `store` like [`start`], reading files inline.
    fn start_inline(store: &TempStore) -> Launch {
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let opener = Opener {
            picker: Rc::new(crate::session::NoPicker),
            loader: crate::session::Loader::Inline,
            links: Rc::new(crate::links::NoLinks),
            disk: Rc::new(crate::disk::StdDisk),
        };
        let launch = launch_with(Some(store.0.clone()), opener, None).expect("the app launches");
        launch.show().expect("the first window shows");
        launch
    }

    /// The small synthetic session written into the store's folder.
    fn write_session(store: &TempStore) -> PathBuf {
        let dir = store.1.join("patient");
        let files =
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL);
        test_corpus::write_files(files, &dir).unwrap();
        dir
    }

    fn open_count(launch: &Launch) -> usize {
        launch
            .session()
            .as_ref()
            .map_or(0, |session| session.workspace().files().len())
    }

    #[test]
    fn paths_given_before_accepting_open_after_accept() {
        let store = TempStore::new("open-after-accept");
        let patient = write_session(&store);
        let launch = start_inline(&store);
        launch.open_paths(vec![patient]);
        assert!(launch.workspace().is_none());

        tick_and_accept(&launch);
        assert_eq!(open_count(&launch), 10);
    }

    #[test]
    fn paths_given_with_the_workspace_open_open_at_once() {
        let store = TempStore::with_file(
            "open-at-once",
            &format!(r#"{{ "accepted_major": {} }}"#, statement::current_major()),
        );
        let patient = write_session(&store);
        let launch = start_inline(&store);
        launch.open_paths(vec![patient.join("ct")]);
        assert_eq!(open_count(&launch), 3);
        launch.open_paths(Vec::new());
        assert_eq!(open_count(&launch), 3);
    }

    // @req-9.6: on the statement's path too, a save that was interrupted is
    // recovered before the files given at launch open: the half-made backup
    // it left in the opened folder is cleaned up first, so it never loads.
    #[test]
    fn accepting_recovers_an_interrupted_save_before_opening_the_launch_files() {
        use sigiledit_save::{FileState, Journal, JournalFile, Phase, SaveFs, StdSaveFs};

        let store = TempStore::new("recover-before-open");
        let patient = write_session(&store);
        let recovery = RecoveryStore::new(store.1.join("data").join("recovery.json"));
        std::fs::create_dir_all(store.1.join("data")).unwrap();
        // A save into a backup folder the user chose, inside the patient
        // folder, killed while preparing: one backup is made, as a file the
        // open would load.
        let backup = patient.join("backups").join("ct-001.dcm");
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let ct = corpus
            .files
            .iter()
            .find(|file| file.name == "good/ct-1.dcm")
            .expect("a corpus file");
        std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
        std::fs::write(&backup, &ct.bytes).unwrap();
        let journal = Journal {
            version: sigiledit_save::journal::JOURNAL_VERSION,
            started: std::time::SystemTime::now(),
            phase: Phase::Preparing,
            backup_folder: Some(patient.join("backups")),
            folders: Vec::new(),
            files: vec![JournalFile {
                target: patient.join("ct").join("ct-001.dcm"),
                temp: patient.join("ct").join(".ct-001.dcm.sigiledit-tmp"),
                backup: Some(backup.clone()),
                len: 0,
                sha256: None,
                state: FileState::BackedUp,
            }],
        };
        StdSaveFs
            .write_journal(&recovery.journal_path(), &journal.to_json().unwrap())
            .unwrap();

        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let opener = Opener {
            picker: Rc::new(crate::session::NoPicker),
            loader: crate::session::Loader::Inline,
            links: Rc::new(crate::links::NoLinks),
            disk: Rc::new(crate::disk::StdDisk),
        };
        let launch = launch_with(Some(store.0.clone()), opener, Some(recovery.clone()))
            .expect("the app launches");
        launch.show().expect("the statement shows");
        launch.open_paths(vec![patient]);
        tick_and_accept(&launch);

        assert!(!backup.exists(), "cleaned up");
        assert!(!recovery.journal_path().exists());
        assert_eq!(open_count(&launch), 10, "the session only, not the backup");
        let window = launch.workspace().expect("the workspace");
        assert!(
            window
                .get_interrupted_save_text()
                .contains("No file was changed.")
        );
    }

    // @req-9.6: at launch, a save that was interrupted is recovered and
    // reported in *Interrupted save* before *Recover unsaved edits* offers
    // the edits left behind.
    #[test]
    fn an_interrupted_save_is_reported_before_unsaved_edits_are_offered() {
        use sigiledit_save::{FileState, Journal, JournalFile, Phase, SaveFs, StdSaveFs};

        let store = TempStore::with_file(
            "interrupted-save",
            &format!(r#"{{ "accepted_major": {} }}"#, statement::current_major()),
        );
        let patient = write_session(&store);
        let recovery = RecoveryStore::new(store.1.join("data").join("recovery.json"));
        // The edits left behind, and a save of them killed while writing
        // its temporary file.
        let record = r#"{"version":1,"files":[],"commands":[]}"#;
        std::fs::create_dir_all(store.1.join("data")).unwrap();
        std::fs::write(recovery.path(), record).unwrap();
        let target = patient.join("ct").join("ct-001.dcm");
        let temp = patient.join("ct").join(".ct-001.dcm.sigiledit-tmp");
        std::fs::write(&temp, b"half written").unwrap();
        let journal = Journal {
            version: sigiledit_save::journal::JOURNAL_VERSION,
            started: std::time::SystemTime::now(),
            phase: Phase::Preparing,
            backup_folder: None,
            folders: Vec::new(),
            files: vec![JournalFile {
                target,
                temp: temp.clone(),
                backup: None,
                len: 0,
                sha256: None,
                state: FileState::Planned,
            }],
        };
        StdSaveFs
            .write_journal(&recovery.journal_path(), &journal.to_json().unwrap())
            .unwrap();

        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let opener = Opener {
            picker: Rc::new(crate::session::NoPicker),
            loader: crate::session::Loader::Inline,
            links: Rc::new(crate::links::NoLinks),
            disk: Rc::new(crate::disk::StdDisk),
        };
        let launch = launch_with(Some(store.0.clone()), opener, Some(recovery.clone()))
            .expect("the app launches");
        let window = launch.workspace().expect("the workspace");
        window.window().set_size(LogicalSize::new(1024.0, 700.0));
        launch.show().expect("the workspace shows");
        slint::platform::update_timers_and_animations();

        let shown = |label: &str| {
            ElementHandle::find_by_accessible_label(&window, label)
                .next()
                .is_some()
        };
        assert!(shown("Interrupted save"));
        assert!(!shown("Recover unsaved edits"), "not yet");
        assert!(
            window.get_interrupted_save_text().ends_with(
                "while saving 1 file, before any file was replaced. No file was changed."
            )
        );
        assert!(!temp.exists(), "cleaned up");
        assert!(!recovery.journal_path().exists());

        ElementHandle::find_by_accessible_label(&window, "OK")
            .next()
            .expect("OK")
            .mock_single_click(PointerEventButton::Left);
        slint::platform::update_timers_and_animations();
        assert!(!shown("Interrupted save"));
        assert!(shown("Recover unsaved edits"));
    }
}
