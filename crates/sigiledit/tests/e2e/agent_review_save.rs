// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of requirement 12.7, review before save, driven through
//! the window at the minimum window, 1024 × 700: an agent connects through
//! the bridge, the user allows it, the agent sets an element and asks to
//! save, and the user answers the *Agent asks to save* prompt.
//!
//! - `smoke_agent_edit_waits_for_approved_save`, the smoke test of *Agent
//!   edits wait for the user's review* (#615): the edit is in pending
//!   changes, labelled as the agent's and with its tool, and nothing is on
//!   disk until the user chooses *Approve save*; then the file is written.
//! - *The user can reject an agent's save*: *Deny* writes nothing, the edit
//!   stays pending, and the agent is told the save was rejected.
//!
//! The connecting helpers are those of `agent_read_tools`.

use std::path::PathBuf;

use serde_json::{Value, json};
use sigiledit::Session;
use sigiledit_mcp::protocol::Response;
use slint::Model;
use test_corpus::{DEFAULT_SEED, SessionSpec};

use super::agent_read_tools::{
    Agent, TempDir, click, connect_and_allow, find, link, open, wait_for,
};

/// The value the agent sets: Institution Name (0008,0080) of the first CT.
const NEW_INSTITUTION: &str = "AGENT HOSPITAL";

/// Whether `bytes` hold `text`.
fn holds(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

/// The synthetic patient open in a window, an agent connected and allowed,
/// and the first CT's path on disk.
fn connected(dir: &TempDir) -> (Session, Agent, PathBuf) {
    test_corpus::write_files(
        test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
        &dir.0.join("patient"),
    )
    .unwrap();
    let session = open();
    session.open_paths(vec![dir.0.join("patient")]);
    // An agent saves in place only inside the agent folders (12.10).
    session.agent().add_folder(dir.0.join("patient"));
    let agent = connect_and_allow(&session, link(&dir.0));
    let ct = dir.0.join("patient").join("ct").join("ct-001.dcm");
    (session, agent, ct)
}

/// The agent sets the first CT's Institution Name with `set_element`: the
/// tool's answer.
fn set_institution(session: &Session, agent: &mut Agent) -> Response {
    let file_id = session
        .workspace()
        .files()
        .iter()
        .find(|open| open.location.file_name() == "ct-001.dcm")
        .expect("the CT is open")
        .id
        .0;
    agent.send_call(
        "set_element",
        json!({ "file_id": file_id, "path": "(0008,0080)", "value": NEW_INSTITUTION }),
    );
    agent.reply_taking_events(session.window())
}

/// The result of a tool's answer.
fn result(reply: &Response) -> Value {
    reply.outcome.clone().expect("the call is answered")
}

// @req-12.7 @e2e @smoke
// Scenario: Agent edits wait for the user's review
//   Given the app is open and an agent is connected
//   When the agent sets an element and asks to save
//   Then the edit is in pending changes, labelled as coming from the agent
//   And nothing is written to disk
//   When the user approves the save
//   Then the file is written
#[test]
fn smoke_agent_edit_waits_for_approved_save() {
    let dir = TempDir::new("agent-review-save");
    let (session, mut agent, ct) = connected(&dir);
    let window = session.window();
    let on_disk = std::fs::read(&ct).unwrap();

    // When the agent sets an element.
    let set = result(&set_institution(&session, &mut agent));
    assert_eq!(set["isError"], false, "{set}");
    let data = &set["structuredContent"]["data"];
    assert_eq!(data["tool"], "set_element");
    assert_eq!(data["written_to_disk"], false);

    // Then it is in pending changes, labelled as the agent's, with the
    // tool's name; nothing is on disk.
    let cards = window.get_pending_cards();
    assert_eq!(cards.row_count(), 1);
    let card = cards.row_data(0).unwrap();
    assert_eq!(card.badge, "AGENT");
    assert!(card.agent);
    assert_eq!(card.tool, "set_element");
    // Pending changes are in the inspector, which folds to its rail at the
    // minimum window (bug 1035): one pixel wider shows it.
    slint::ComponentHandle::window(window).set_size(slint::LogicalSize::new(1025.0, 700.0));
    assert_eq!(
        find(window, "Agent tool").accessible_value().as_deref(),
        Some("set_element")
    );
    assert_eq!(std::fs::read(&ct).unwrap(), on_disk, "nothing written");

    // When it asks to save: the prompt, its three buttons and the mode.
    agent.send_call("request_save", json!({}));
    wait_for(window, |window| window.get_agent_save_open());
    assert_eq!(
        find(window, "Save request").accessible_value().as_deref(),
        Some("Test Agent wants to save 1 pending edit: Set Institution Name.")
    );
    assert_eq!(
        find(window, "Save mode").accessible_value().as_deref(),
        Some("Mode: save in place · 1 file")
    );
    for button in ["Deny", "Review changes", "Approve save"] {
        let element = find(window, button);
        assert!(element.size().width > 0.0, "{button}");
        assert!(element.absolute_position().y + element.size().height <= 700.0);
    }
    assert_eq!(
        std::fs::read(&ct).unwrap(),
        on_disk,
        "still nothing written"
    );

    // When the user approves: the file is written, and the agent is told.
    click(window, "Approve save");
    let saved = result(&agent.reply_taking_events(window));
    assert_eq!(saved["isError"], false, "{saved}");
    let data = &saved["structuredContent"]["data"];
    assert_eq!(data["approved"], true);
    assert_eq!(data["files_written"], 1);
    assert!(!window.get_agent_save_open());
    let written = std::fs::read(&ct).unwrap();
    assert_ne!(written, on_disk);
    assert!(holds(&written, NEW_INSTITUTION));
    assert_eq!(window.get_pending_count(), 0);
}

// @req-12.7 @e2e
// Scenario: The user can reject an agent's save
//   Given an agent has asked to save
//   When the user rejects it
//   Then nothing is written and the agent is told the save was rejected
#[test]
#[ignore = "e2e"]
fn agent_save_rejected_by_user() {
    let dir = TempDir::new("agent-reject-save");
    let (session, mut agent, ct) = connected(&dir);
    let window = session.window();
    let on_disk = std::fs::read(&ct).unwrap();
    assert_eq!(
        result(&set_institution(&session, &mut agent))["isError"],
        false
    );
    agent.send_call("request_save", json!({}));
    wait_for(window, |window| window.get_agent_save_open());

    click(window, "Deny");
    let rejected = result(&agent.reply_taking_events(window));
    assert_eq!(rejected["isError"], true);
    assert_eq!(rejected["content"][0]["text"], "rejected by user");
    assert!(!window.get_agent_save_open());
    assert_eq!(std::fs::read(&ct).unwrap(), on_disk, "nothing written");
    assert!(!holds(&std::fs::read(&ct).unwrap(), NEW_INSTITUTION));
    assert_eq!(window.get_pending_count(), 1, "the edit is still pending");
}
