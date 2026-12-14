// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of requirement 5.10, plan scope: the RT Ion Plan and
//! brachytherapy plan rows of its `@integration` scenario (#561), driven
//! through the window, headless, on the plans session written to a
//! temporary folder.
//!
//! Each plan opens in the plan view as a read-only summary with no edit
//! control, and its tags stay editable in the tag tree. The photon and
//! electron rows, where semantic editing is available, are checked by the
//! stories that add the semantic edits.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::items::AccessibleRole;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, InspectorView, PlanField};
use sigiledit_dicom::{ElementPath, Value};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use test_corpus::{
    BRACHY_PLAN, DEFAULT_SEED, ION_PLAN, KnownPlanSummary, brachy_plan_summary, ion_plan_summary,
    plans_session,
};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The plans session in a folder of its own, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-integration-plan-scope-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        test_corpus::write_files(plans_session(DEFAULT_SEED), &dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SigilEdit at the narrowest window that shows the inspector open,
/// 1025 × 700 (at the minimum, 1024, it folds to its rail), with `dir`
/// open.
fn open(dir: &TempDir) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the window opens");
    session
        .window()
        .window()
        .set_size(LogicalSize::new(1025.0, 700.0));
    session.window().show().expect("the window shows");
    session.open_paths(vec![dir.0.clone()]);
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn click(element: &ElementHandle) {
    element.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

/// Scrolls the area labelled `area` by the wheel over its middle.
fn scroll(window: &AppWindow, area: &str, dy: f32) {
    let area = find(window, area);
    let (at, size) = (area.absolute_position(), area.size());
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
            delta_x: 0.0,
            delta_y: dy,
        });
    slint::platform::update_timers_and_animations();
}

/// Whether `element` lies inside the area labelled `area`.
fn inside(window: &AppWindow, element: &ElementHandle, area: &str) -> bool {
    let area = find(window, area);
    let (at, size) = (element.absolute_position(), element.size());
    let (area_at, area_size) = (area.absolute_position(), area.size());
    at.y >= area_at.y && at.y + size.height <= area_at.y + area_size.height + 0.5
}

/// Selects the instance labelled `label` in the patient tree, scrolling
/// the tree until it is in view, as the user would.
fn select_instance(window: &AppWindow, label: &str) {
    for _ in 0..50 {
        if let Some(row) = ElementHandle::find_by_accessible_label(window, label)
            .find(|row| inside(window, row, "Patient tree"))
        {
            click(&row);
            return;
        }
        scroll(window, "Patient tree", -84.0);
    }
    panic!("no patient tree row {label:?}");
}

/// Scrolls the tag table from its top until the row labelled `label` is
/// wholly in view, and returns it. RT Plan Label is near the end of these
/// small plans, so the table may not scroll it any higher.
fn reveal(window: &AppWindow, label: &str) -> ElementHandle {
    scroll(window, "Tag table", 100_000.0);
    for _ in 0..200 {
        let table = find(window, "Tag table");
        let bottom = table.absolute_position().y + table.size().height;
        if let Some(row) = ElementHandle::find_by_accessible_label(window, label).next()
            && row.absolute_position().y + row.size().height <= bottom
        {
            return row;
        }
        scroll(window, "Tag table", -28.0);
    }
    panic!("no tag table row {label:?}");
}

/// Presses and releases `text`, one key.
fn press(window: &AppWindow, text: impl Into<SharedString>) {
    let text = text.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// Clicks the tag table row labelled `label`, scrolled into view, presses
/// Enter, types `text` over the value, and presses Enter.
fn edit(window: &AppWindow, label: &str, text: &str) {
    click(&reveal(window, label));
    press(window, Key::Return);
    for c in text.chars() {
        press(window, c.to_string());
    }
    press(window, Key::Return);
}

fn fields(window: &AppWindow) -> Vec<PlanField> {
    window.get_plan_fields().iter().collect()
}

/// The fields a summary of `answer` shows, each a label and its value.
fn expected_fields(answer: &KnownPlanSummary, label: &str) -> Vec<(String, String)> {
    let mut fields = vec![
        ("Plan label".to_owned(), label.to_owned()),
        ("Plan type".to_owned(), answer.plan_type.to_owned()),
    ];
    if answer.plan_type == "RT Ion Plan" {
        fields.push(("Ion beams".to_owned(), answer.ion_beams.to_string()));
    } else {
        fields.push((
            "Application setups".to_owned(),
            answer.application_setups.to_string(),
        ));
        fields.push(("Sources".to_owned(), answer.sources.to_string()));
    }
    fields
}

/// What the summary shows now, each field a label and its value.
fn shown_fields(window: &AppWindow) -> Vec<(String, String)> {
    fields(window)
        .iter()
        .map(|field| (field.label.to_string(), field.value.to_string()))
        .collect()
}

/// RT Plan Label (300A,0002).
const RT_PLAN_LABEL: u32 = 0x300A_0002;

/// The text of RT Plan Label in the open file `name`, as the workspace
/// holds it.
fn plan_label(session: &Session, name: &str) -> String {
    let workspace = session.workspace();
    let file = workspace
        .files()
        .iter()
        .find(|f| f.location.file_name() == name)
        .unwrap();
    let element =
        sigiledit_model::tags::path::element_at(&file.file, &ElementPath::top(RT_PLAN_LABEL))
            .unwrap();
    match &element.value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
        other => panic!("RT Plan Label is {other:?}"),
    }
}

/// @req-5.10 @integration
/// Scenario Outline: Semantic edits cover photon and electron plans only,
/// for the rows RT Ion Plan and brachytherapy plan. With the synthetic
/// patient open, the user opens the plan in the RTPLAN view; semantic
/// editing is unavailable, the view showing a read-only summary with no
/// edit control; and tag editing works.
#[test]
fn ion_and_brachytherapy_plans_get_a_read_only_summary_and_tag_editing() {
    let dir = TempDir::new("summary");
    let session = open(&dir);
    let window = session.window();
    for (path, answer) in [
        (ION_PLAN, ion_plan_summary()),
        (BRACHY_PLAN, brachy_plan_summary()),
    ] {
        let name = path.rsplit('/').next().unwrap();
        select_instance(window, &format!("{name}, 1 of 1"));
        assert_eq!(window.get_inspector_view(), InspectorView::Plan, "{name}");

        // A read-only summary: no beams, the known answers, no control.
        assert!(window.get_plan_summary(), "{name}");
        assert_eq!(window.get_plan_rows().row_count(), 0, "{name}");
        assert_eq!(
            window.get_plan_subtitle(),
            format!("RTPLAN · {}", answer.plan_type)
        );
        assert_eq!(shown_fields(window), expected_fields(&answer, answer.label));
        let view = find(window, "Plan view");
        assert!(inside(
            window,
            &find(window, &format!("Plan label: {}", answer.label)),
            "Plan view"
        ));
        assert!(
            ElementHandle::find_by_accessible_label(
                window,
                "Read-only summary. Edit this plan's tags in the tag tree."
            )
            .next()
            .is_some()
        );
        let controls: Vec<AccessibleRole> = view
            .query_descendants()
            .find_all()
            .iter()
            .filter_map(ElementHandle::accessible_role)
            .filter(|role| {
                matches!(
                    role,
                    AccessibleRole::Button
                        | AccessibleRole::Checkbox
                        | AccessibleRole::Combobox
                        | AccessibleRole::Slider
                        | AccessibleRole::Spinbox
                        | AccessibleRole::Switch
                        | AccessibleRole::TextInput
                        | AccessibleRole::RadioButton
                )
            })
            .collect();
        assert!(controls.is_empty(), "{name}: {controls:?}");

        // Tag editing works: RT Plan Label, through the tag table.
        let pending = session.workspace().pending().len();
        let new_label = format!("{}2", answer.label);
        edit(window, "(300A,0002) RT Plan Label", &new_label);
        assert_eq!(session.workspace().pending().len(), pending + 1, "{name}");
        assert_eq!(plan_label(&session, name), new_label);
        assert_eq!(shown_fields(window), expected_fields(&answer, &new_label));
        assert!(window.get_plan_summary());
    }
}
