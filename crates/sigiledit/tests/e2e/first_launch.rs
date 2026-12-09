// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests for requirement 1.20, the "Not for clinical use"
//! statement: the scenarios of requirement #529. The first is also the smoke
//! test. Editing and saving a file are not built yet, so "the saved file
//! contains no marking" (#529, #557) is left to the save stories; this story
//! writes nothing but the acceptance in the settings file.

use std::fs;
use std::path::PathBuf;

use i_slint_backend_testing::{ElementHandle, ElementQuery};
use sigiledit::settings::{FILE_NAME, SettingsStore};
use sigiledit::statement::{HEADING, STATEMENT_TEXT};
use sigiledit::ui::{AppIcon, AppWindow, StatementWindow};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize};

const CHECK_LABEL: &str = "I understand that SigilEdit is not for clinical use.";

/// A settings store in a new, empty folder for one test, removed when dropped.
struct TempStore(SettingsStore, PathBuf);

impl TempStore {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-e2e-first-launch-{test}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(SettingsStore::new(dir.join(FILE_NAME)), dir)
    }
}

impl Drop for TempStore {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.1);
    }
}

/// Starts the app on `store`, headless, as `main` does.
fn start(store: &TempStore) -> sigiledit::Launch {
    let launch = sigiledit::launch(Some(store.0.clone()), None).expect("the app launches");
    if let Some(statement) = launch.statement() {
        statement.window().set_size(LogicalSize::new(1024.0, 700.0));
    }
    launch.show().expect("the first window shows");
    launch
}

fn find(root: &impl ComponentHandle, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(root, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn statement(launch: &sigiledit::Launch) -> StatementWindow {
    launch
        .statement()
        .expect("the statement shows")
        .clone_strong()
}

fn tick_and_accept(window: &StatementWindow) {
    find(window, CHECK_LABEL).mock_single_click(PointerEventButton::Left);
    find(window, "Accept and continue").mock_single_click(PointerEventButton::Left);
}

/// Every accessible label in `window` that mentions clinical use.
fn clinical_labels(window: &AppWindow) -> Vec<String> {
    ElementQuery::from_root(window)
        .match_descendants()
        .find_all()
        .into_iter()
        .filter_map(|element| element.accessible_label())
        .map(|label| label.to_string())
        .filter(|label| label.to_lowercase().contains("clinical"))
        .collect()
}

#[test]
fn smoke_first_launch_shows_the_statement() {
    i_slint_backend_testing::init_no_event_loop();
    let store = TempStore::new("smoke");
    let launch = start(&store);

    let window = statement(&launch);
    assert!(window.window().is_visible());
    find(&window, HEADING);
    find(&window, STATEMENT_TEXT);
    assert!(launch.workspace().is_none(), "the workspace is not open");
}

#[test]
fn smoke_first_launch_shows_the_app_icon() {
    i_slint_backend_testing::init_no_event_loop();
    let store = TempStore::new("smoke-icon");
    let launch = start(&store);

    let window = statement(&launch);
    let mark = find(&window, "SigilEdit mark");
    assert_eq!((mark.size().width, mark.size().height), (36.0, 36.0));
    let icon = window.global::<AppIcon>().get_image();
    assert_eq!((icon.size().width, icon.size().height), (256, 256));
}

#[test]
#[ignore = "e2e"]
fn first_launch_requires_accepting_the_statement() {
    i_slint_backend_testing::init_no_event_loop();
    let store = TempStore::new("accept");
    let launch = start(&store);
    let window = statement(&launch);

    find(&window, "Accept and continue").mock_single_click(PointerEventButton::Left);
    assert!(launch.workspace().is_none());

    tick_and_accept(&window);
    let workspace = launch.workspace().expect("the workspace opens");
    assert!(workspace.window().is_visible());
    assert!(!window.window().is_visible());
    find(&workspace, "Tag panel");
}

#[test]
#[ignore = "e2e"]
fn declining_quits_and_the_statement_shows_again() {
    i_slint_backend_testing::init_no_event_loop();
    let store = TempStore::new("decline");
    let launch = start(&store);
    let window = statement(&launch);

    find(&window, "Quit").mock_single_click(PointerEventButton::Left);
    assert!(!window.window().is_visible());
    assert!(launch.workspace().is_none());
    assert!(!store.0.path().exists(), "nothing is written");

    let again = start(&store);
    assert!(statement(&again).window().is_visible());
    assert!(again.workspace().is_none());
}

#[test]
#[ignore = "e2e"]
fn accepted_statement_stays_out_of_daily_use() {
    i_slint_backend_testing::init_no_event_loop();
    let store = TempStore::new("daily-use");
    let first = start(&store);
    tick_and_accept(&statement(&first));
    drop(first);

    let launch = start(&store);
    assert!(launch.statement().is_none(), "no statement on later starts");
    let workspace = launch.workspace().expect("the workspace opens");
    workspace.window().set_size(LogicalSize::new(1440.0, 900.0));
    assert!(workspace.window().is_visible());
    assert_eq!(
        clinical_labels(&workspace),
        Vec::<String>::new(),
        "no banner"
    );

    // Help › About SigilEdit shows the same statement.
    slint::platform::update_timers_and_animations();
    find(&workspace, "Help").mock_single_click(PointerEventButton::Left);
    ElementHandle::find_by_accessible_label(&workspace, "About SigilEdit")
        .find(|element| element.type_name().as_deref() == Some("Text"))
        .expect("Help › About SigilEdit")
        .mock_single_click(PointerEventButton::Left);
    let about = ElementQuery::from_root(&workspace)
        .match_descendants()
        .find_all()
        .into_iter()
        .filter_map(|element| element.accessible_label())
        .find(|label| label.contains(STATEMENT_TEXT));
    assert!(about.is_some(), "About holds the statement");

    // The settings file holds the acceptance and the panel layout (the side
    // panels and the tag table's columns) only.
    let file: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(store.0.path()).unwrap()).unwrap();
    let mut keys: Vec<_> = file.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "accepted_major",
            "inspector_collapsed",
            "inspector_width",
            "length_column_width",
            "name_column_width",
            "patient_collapsed",
            "patient_width",
            "theme",
            "vm_column_width",
            "vr_column_width"
        ]
    );
}
