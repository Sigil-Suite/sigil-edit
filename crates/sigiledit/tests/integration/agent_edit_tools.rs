// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of requirements 12.2 and 12.4, the agent's tag tools:
//! the `@integration` scenarios *A tool and its UI action behave the same*
//! (#610) and *Edit tools exist for each kind of operation* (#612), for the
//! six tag operations.
//!
//! For each operation the same files are open in two sessions. One runs the
//! UI action through the window's own callbacks, as the user's clicks and
//! keys do; the other runs the tool, called on a thread of its own as a
//! connection calls it, while the test takes its request as the event loop
//! would. Both give the same pending command, but for its source and the
//! tool named on it, the same validation result, and the same undo and
//! redo.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::TreeRowKind;
use sigiledit_mcp::transport::memory::MemoryTransport;
use sigiledit_mcp::{AgentFolders, SessionContext, SessionKind, ToolRegistry};
use sigiledit_model::{Command, CommandKind, FileId, Source, tags};
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, SessionSpec};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sigiledit-it-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        test_corpus::write_files(
            test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
            &dir.join("patient"),
        )
        .unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A session context that allows everything: the handler's gates are
/// tested in `sigiledit_mcp`; these tests call the tools themselves.
struct Allowed;

impl SessionContext for Allowed {
    fn kind(&self) -> SessionKind {
        SessionKind::Windowed
    }
    fn access_on(&self) -> bool {
        true
    }
    fn knows_client(&self, _: &str) -> bool {
        true
    }
    fn folders(&self) -> AgentFolders {
        AgentFolders::default()
    }
    fn client(&self) -> Option<&str> {
        Some("Test Agent")
    }
}

/// A headless workspace, 1024 × 700, reading inline, with the synthetic
/// patient of `dir` open.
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
        .set_size(LogicalSize::new(1024.0, 700.0));
    session.window().show().expect("the window shows");
    session.open_paths(vec![dir.0.join("patient")]);
    session
}

/// The UI's session and the agent's, on the same files, and the agent's
/// tools.
fn pair(dir: &TempDir) -> (Session, Session, ToolRegistry) {
    let user = open(dir);
    let agent = open(dir);
    let access = agent.agent();
    access.set_transport(Arc::new(MemoryTransport::new()));
    access.set_access(true);
    let mut tools = ToolRegistry::with_builtins();
    sigiledit::agent::tools::register(&mut tools, access.view());
    (user, agent, tools)
}

/// Calls the tool `name` on a thread of its own, while this thread takes
/// its request, as the event loop would.
fn call(
    session: &Session,
    tools: &ToolRegistry,
    name: &str,
    arguments: Value,
) -> Result<Value, String> {
    let tools = tools.clone();
    let name = name.to_owned();
    let running = std::thread::spawn(move || (tools.get(&name).unwrap().run)(&arguments, &Allowed));
    loop {
        session.agent().take_events();
        if running.is_finished() {
            return running.join().unwrap();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The open file named `name`.
fn file(session: &Session, name: &str) -> FileId {
    session
        .workspace()
        .files()
        .iter()
        .find(|open| open.location.file_name() == name)
        .unwrap_or_else(|| panic!("{name} is open"))
        .id
}

/// The instance `name`'s row of the patient tree.
fn tree_row(session: &Session, name: &str) -> i32 {
    session
        .window()
        .get_tree_rows()
        .iter()
        .find(|row| row.kind == TreeRowKind::Instance && row.label.contains(name))
        .unwrap_or_else(|| panic!("a tree row {name}"))
        .index
}

/// Shows the instance `name` in the tag table, as a click on its row.
fn show(session: &Session, name: &str) {
    session
        .window()
        .invoke_tree_row_clicked(tree_row(session, name));
}

/// The index of the tag table row of `tag`, the `nth` such.
fn tag_row(session: &Session, tag: &str, nth: usize) -> i32 {
    session
        .window()
        .get_tag_rows()
        .iter()
        .filter(|row| row.tag == tag)
        .nth(nth)
        .unwrap_or_else(|| panic!("a tag table row {tag}"))
        .index
}

/// The pending commands, each as the UI's would be: from the user, naming
/// no tool.
fn as_users(session: &Session) -> Vec<Command> {
    session
        .workspace()
        .pending()
        .iter()
        .cloned()
        .map(|command| Command {
            source: Source::User,
            tool: None,
            ..command
        })
        .collect()
}

/// The open files, as they are now.
fn files(session: &Session) -> Vec<sigiledit_dicom::DicomFile> {
    session
        .workspace()
        .files()
        .iter()
        .map(|open| open.file.clone())
        .collect()
}

/// Then both have the same pending command, of `kind`, the agent's from
/// the agent and named with `tool`; and undo and redo change both alike.
fn same_command(user: &Session, agent: &Session, kind: CommandKind, tool: &str) {
    let ui = user.workspace().pending().to_vec();
    assert_eq!(ui.len(), 1, "{tool}: the UI action stages one command");
    assert_eq!(ui[0].kind, kind, "{tool}");
    assert_eq!(ui[0].source, Source::User);
    let by_agent = agent
        .workspace()
        .pending()
        .last()
        .cloned()
        .expect("the tool's command");
    assert_eq!(by_agent.source, Source::Agent, "{tool}");
    assert_eq!(by_agent.tool.as_deref(), Some(tool));
    assert_eq!(as_users(agent), ui, "{tool}: the same command");
    assert_eq!(files(agent), files(user), "{tool}: the same files");
    assert!(user.undo() && agent.undo(), "{tool}");
    assert_eq!(files(agent), files(user), "{tool}: undone alike");
    assert!(user.workspace().pending().is_empty() && agent.workspace().pending().is_empty());
    assert!(user.redo() && agent.redo(), "{tool}");
    assert_eq!(as_users(agent), ui, "{tool}: redone alike");
    assert_eq!(files(agent), files(user));
}

// @req-12.2 @req-12.4 @integration
// Scenario: A tool and its UI action behave the same
//   Given the same file open in two sessions
//   When one session sets an element through the UI and the other through the MCP tool
//   Then both have the same pending command, the same validation result and the same undo behaviour
#[test]
fn set_element_matches_editing_a_value_in_place() {
    let dir = TempDir::new("parity-set");
    let (user, agent, tools) = pair(&dir);
    let window = user.window();
    show(&user, "ct-001.dcm");
    window.invoke_tag_row_clicked(tag_row(&user, "(0008,0080)", 0));
    window.invoke_edit_value();
    window.invoke_value_edited("PARITY HOSPITAL".into());
    window.invoke_value_enter();
    let ct = file(&agent, "ct-001.dcm");
    call(
        &agent,
        &tools,
        "set_element",
        json!({ "file_id": ct.0, "path": "(0008,0080)", "value": "PARITY HOSPITAL" }),
    )
    .unwrap();
    same_command(&user, &agent, CommandKind::SetValue, "set_element");

    // The same validation result: a value the UI blocks stays in its field
    // with the reason, and the tool is refused with that reason. Neither
    // stages anything.
    let blocked = "not a number";
    window.invoke_tag_row_clicked(tag_row(&user, "(0018,0050)", 0));
    window.invoke_edit_value();
    window.invoke_value_edited(blocked.into());
    window.invoke_value_enter();
    assert!(user.editing().is_some(), "the edit stays open");
    assert_eq!(user.workspace().pending().len(), 1);
    let reason = {
        let workspace = agent.workspace();
        let node = tags::parse_path(&workspace.get(ct).unwrap().file, "(0018,0050)").unwrap();
        workspace
            .edit_target(ct, &node)
            .unwrap()
            .stage(blocked, false)
            .unwrap_err()
            .reason()
    };
    let refused = call(
        &agent,
        &tools,
        "set_element",
        json!({ "file_id": ct.0, "path": "(0018,0050)", "value": blocked }),
    )
    .unwrap_err();
    assert_eq!(refused, reason);
    assert_eq!(agent.workspace().pending().len(), 1);
}

// @req-12.2 @req-12.4 @integration: add an element.
#[test]
fn add_element_matches_the_add_element_panel() {
    let dir = TempDir::new("parity-add");
    let (user, agent, tools) = pair(&dir);
    let window = user.window();
    show(&user, "ct-001.dcm");
    window.invoke_add_element_requested();
    assert!(window.get_add_open());
    window.invoke_add_query_edited("OperatorsName".into());
    window.invoke_add_confirmed();
    let ct = file(&agent, "ct-001.dcm");
    call(
        &agent,
        &tools,
        "add_element",
        json!({ "file_id": ct.0, "tag": "OperatorsName" }),
    )
    .unwrap();
    same_command(&user, &agent, CommandKind::AddElement, "add_element");
    // Added again, both are refused alike: the element is there.
    window.invoke_value_cancel();
    window.invoke_add_element_requested();
    window.invoke_add_query_edited("OperatorsName".into());
    window.invoke_add_confirmed();
    assert_eq!(user.workspace().pending().len(), 1);
    let refused = call(
        &agent,
        &tools,
        "add_element",
        json!({ "file_id": ct.0, "tag": "OperatorsName" }),
    )
    .unwrap_err();
    assert!(refused.contains("already present"), "{refused}");
    assert_eq!(agent.workspace().pending().len(), 1);
}

// @req-12.2 @req-12.4 @integration: delete an element.
#[test]
fn delete_element_matches_edit_delete_element() {
    let dir = TempDir::new("parity-delete");
    let (user, agent, tools) = pair(&dir);
    let window = user.window();
    show(&user, "ct-001.dcm");
    window.invoke_tag_row_clicked(tag_row(&user, "(0008,0050)", 0));
    window.invoke_delete_element();
    let ct = file(&agent, "ct-001.dcm");
    call(
        &agent,
        &tools,
        "delete_element",
        json!({ "file_id": ct.0, "path": "(0008,0050)" }),
    )
    .unwrap();
    same_command(&user, &agent, CommandKind::DeleteElement, "delete_element");
}

// @req-12.2 @req-12.4 @integration: add a sequence item.
#[test]
fn add_sequence_item_matches_add_item() {
    let dir = TempDir::new("parity-add-item");
    let (user, agent, tools) = pair(&dir);
    let window = user.window();
    show(&user, "rtplan-01.dcm");
    window.invoke_tag_row_clicked(tag_row(&user, "(300A,00B0)", 0));
    window.invoke_add_item();
    let plan = file(&agent, "rtplan-01.dcm");
    call(
        &agent,
        &tools,
        "add_sequence_item",
        json!({ "file_id": plan.0, "path": "(300A,00B0)" }),
    )
    .unwrap();
    same_command(&user, &agent, CommandKind::ItemAdd, "add_sequence_item");
}

// @req-12.2 @req-12.4 @integration: remove a sequence item.
#[test]
fn remove_sequence_item_matches_remove_item() {
    let dir = TempDir::new("parity-remove-item");
    let (user, agent, tools) = pair(&dir);
    let window = user.window();
    show(&user, "rtplan-01.dcm");
    let sequence = tag_row(&user, "(300A,00B0)", 0);
    window.invoke_tag_caret_clicked(sequence);
    // The first item's row is the one right below its sequence.
    window.invoke_tag_row_clicked(sequence + 1);
    window.invoke_remove_item();
    let plan = file(&agent, "rtplan-01.dcm");
    call(
        &agent,
        &tools,
        "remove_sequence_item",
        json!({ "file_id": plan.0, "path": "(300A,00B0)[1]" }),
    )
    .unwrap();
    same_command(
        &user,
        &agent,
        CommandKind::ItemRemove,
        "remove_sequence_item",
    );
}

// @req-12.2 @req-12.4 @integration: bulk edit across a selection.
#[test]
fn bulk_edit_matches_bulk_edit_selection() {
    let dir = TempDir::new("parity-bulk");
    let (user, agent, tools) = pair(&dir);
    let window = user.window();
    window.invoke_tree_row_clicked(tree_row(&user, "ct-001.dcm"));
    window.invoke_tree_row_ctrl_clicked(tree_row(&user, "ct-002.dcm"));
    window.invoke_bulk_edit_requested();
    assert!(window.get_bulk_open());
    window.invoke_bulk_element_edited("InstitutionName".into());
    window.invoke_bulk_value_edited("BULK SITE".into());
    window.invoke_bulk_confirmed();
    let ids = [file(&agent, "ct-001.dcm").0, file(&agent, "ct-002.dcm").0];
    call(
        &agent,
        &tools,
        "bulk_edit",
        json!({ "file_ids": ids, "tag": "InstitutionName", "value": "BULK SITE" }),
    )
    .unwrap();
    same_command(&user, &agent, CommandKind::BulkEdit, "bulk_edit");
}
