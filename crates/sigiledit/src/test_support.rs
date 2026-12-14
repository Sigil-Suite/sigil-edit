// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Helpers the app's UI tests share: the headless backend, finding elements
//! by their accessible label, a picker the test controls, and a folder
//! holding a synthetic session.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle, LogicalSize};

use crate::links::{LinkOpener, NoLinks};
use crate::session::Picked;
use crate::settings::SharedSettings;
use crate::ui::AppWindow;
use crate::{Loader, Opener, Picker, Session, build_session};

thread_local! {
    /// Whether the testing backend is set up on this test thread.
    pub(crate) static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// Whether an element labelled `label` exists.
pub(crate) fn exists(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

/// The first element labelled `label`.
pub(crate) fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// A picker that returns what the test set, and counts its calls.
#[derive(Default)]
pub(crate) struct FakePicker {
    pub(crate) files: Vec<PathBuf>,
    pub(crate) folder: Vec<PathBuf>,
    pub(crate) dicomdir: Vec<PathBuf>,
    pub(crate) dictionary: Vec<PathBuf>,
    pub(crate) csv: Option<PathBuf>,
    pub(crate) backup_folder: Option<PathBuf>,
    pub(crate) output_folder: Option<PathBuf>,
    pub(crate) change_log_folder: Option<PathBuf>,
    pub(crate) report_folder: Option<PathBuf>,
    pub(crate) agent_folder: Option<PathBuf>,
    pub(crate) calls: Cell<usize>,
    /// Whether the folder picker answers only later, as the browser's
    /// does: its blocking `pick_folder` then picks nothing, and
    /// `pick_folder_then` keeps its callback in `later` for the test to
    /// answer.
    pub(crate) answers_later: bool,
    pub(crate) later: RefCell<Option<Picked>>,
}

impl Picker for FakePicker {
    fn pick_files(&self) -> Vec<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.files.clone()
    }
    fn pick_folder(&self) -> Vec<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        if self.answers_later {
            return Vec::new();
        }
        self.folder.clone()
    }
    fn pick_folder_then(&self, done: Picked) {
        if self.answers_later {
            self.calls.set(self.calls.get() + 1);
            *self.later.borrow_mut() = Some(done);
        } else {
            done(Ok(self.pick_folder()));
        }
    }
    fn pick_dicomdir(&self) -> Vec<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.dicomdir.clone()
    }
    fn pick_private_dictionary(&self) -> Vec<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.dictionary.clone()
    }
    fn pick_csv_save(&self) -> Option<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.csv.clone()
    }
    fn pick_backup_folder(&self) -> Option<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.backup_folder.clone()
    }
    fn pick_output_folder(&self) -> Option<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.output_folder.clone()
    }
    fn pick_change_log_folder(&self) -> Option<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.change_log_folder.clone()
    }
    fn pick_report_folder(&self) -> Option<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.report_folder.clone()
    }
    fn pick_agent_folder(&self) -> Option<PathBuf> {
        self.calls.set(self.calls.get() + 1);
        self.agent_folder.clone()
    }
}

/// A link opener that records the links it is asked to open, and the
/// files to show in their folder, and opens none.
#[derive(Default)]
pub(crate) struct FakeLinks {
    pub(crate) opened: RefCell<Vec<String>>,
    pub(crate) shown: RefCell<Vec<PathBuf>>,
}

impl LinkOpener for FakeLinks {
    fn open(&self, url: &str) {
        self.opened.borrow_mut().push(url.to_owned());
    }

    fn show_in_folder(&self, file: &std::path::Path) {
        self.shown.borrow_mut().push(file.to_path_buf());
    }
}

/// A temporary folder for one test, removed when dropped.
pub(crate) struct SessionDir(PathBuf);

impl SessionDir {
    /// A folder holding the small synthetic session in `patient/`, with a
    /// DICOMDIR for it.
    pub(crate) fn new(test: &str) -> Self {
        let dir = Self::empty(test);
        let files =
            test_corpus::session(test_corpus::DEFAULT_SEED, &test_corpus::SessionSpec::SMALL);
        test_corpus::write_files(files.clone(), &dir.path("patient")).unwrap();
        let dicomdir = test_corpus::dicomdir(&files, &[]);
        std::fs::write(dir.path("patient/DICOMDIR"), dicomdir.bytes).unwrap();
        dir
    }

    /// A folder holding `files`, a synthetic session such as
    /// [`test_corpus::plans_session`], in `patient/`.
    pub(crate) fn with_files(test: &str, files: Vec<test_corpus::CorpusFile>) -> Self {
        let dir = Self::empty(test);
        test_corpus::write_files(files, &dir.path("patient")).unwrap();
        dir
    }

    /// An empty folder.
    pub(crate) fn empty(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-app-open-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        SessionDir(std::fs::canonicalize(dir).unwrap())
    }

    /// The path `relative`, with `/` separators, in the folder.
    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(self.0.clone(), |path, part| path.join(part))
    }

    /// The path `relative` in the folder, written as the app shows a path.
    /// The folder is canonical, so on Windows its path starts with `\\?\`,
    /// which the app never shows: this drops it, and is written here
    /// rather than calling the app's own code, so a test checks that code.
    pub(crate) fn shown(&self, relative: &str) -> String {
        let text = self.path(relative).to_string_lossy().into_owned();
        match text.strip_prefix(r"\\?\UNC\") {
            Some(rest) => format!(r"\\{rest}"),
            None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
        }
    }
}

impl Drop for SessionDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The narrowest window that shows the inspector open: one pixel wider
/// than the minimum window, where it folds to its rail (bug 1035).
pub(crate) const INSPECTOR_WINDOW_WIDTH: f32 = crate::layout::INSPECTOR_FOLD_WIDTH + 1.0;

/// Widens `session`'s window to [`INSPECTOR_WINDOW_WIDTH`], at the minimum
/// height, so the inspector is open: for the tests of what it shows.
pub(crate) fn unfold_inspector(session: &Session) {
    session
        .window()
        .window()
        .set_size(LogicalSize::new(INSPECTOR_WINDOW_WIDTH, 700.0));
}

/// A headless session at 1024 × 700 that reads inline, with `picker`, and
/// opens no links. The inspector is folded to its rail there: see
/// [`unfold_inspector`].
pub(crate) fn open_session(picker: Rc<FakePicker>) -> Session {
    open_session_with_links(picker, Rc::new(NoLinks))
}

/// [`open_session`], with the card's links opened through `links`.
pub(crate) fn open_session_with_links(
    picker: Rc<FakePicker>,
    links: Rc<dyn LinkOpener>,
) -> Session {
    open_session_with(SharedSettings::load(None), picker, links)
}

/// [`open_session`] on `settings`, such as those of a settings file.
pub(crate) fn open_session_with_settings(settings: SharedSettings) -> Session {
    open_session_with(settings, Rc::default(), Rc::new(NoLinks))
}

/// [`open_session`] on `settings`, with `picker`: for agent access, whose
/// folders the picker picks.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_agent_session(picker: Rc<FakePicker>, settings: SharedSettings) -> Session {
    open_session_with(settings, picker, Rc::new(NoLinks))
}

/// [`open_session`], opening and saving through `disk`.
pub(crate) fn open_session_with_disk(disk: Rc<dyn crate::disk::Disk>) -> Session {
    open_session_on(
        SharedSettings::load(None),
        Rc::default(),
        Rc::new(NoLinks),
        disk,
    )
}

fn open_session_with(
    settings: SharedSettings,
    picker: Rc<FakePicker>,
    links: Rc<dyn LinkOpener>,
) -> Session {
    open_session_on(settings, picker, links, Rc::new(crate::disk::StdDisk))
}

fn open_session_on(
    settings: SharedSettings,
    picker: Rc<FakePicker>,
    links: Rc<dyn LinkOpener>,
    disk: Rc<dyn crate::disk::Disk>,
) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = build_session(
        settings,
        Opener {
            picker,
            loader: Loader::Inline,
            links,
            disk,
        },
    )
    .expect("the window opens");
    session
        .window()
        .window()
        .set_size(LogicalSize::new(1024.0, 700.0));
    session.window().show().expect("the window shows");
    session
}
