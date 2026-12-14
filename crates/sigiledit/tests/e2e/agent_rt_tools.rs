// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end test of requirement 12.5, an RT semantic tool driven through
//! the bridge, at the minimum window, 1024 × 700: an agent connects, the
//! user allows it, and the agent sets a beam's couch angle with
//! `set_beam_angle`. The edit is in pending changes, labelled as the
//! agent's with the tool's name, and nothing is written to disk.
//!
//! The connecting helpers are those of `agent_read_tools`.

use serde_json::json;
use slint::Model;
use test_corpus::DEFAULT_SEED;

use super::agent_read_tools::{TempDir, connect_and_allow, find, link, open};

// @req-12.5 @req-12.7 @e2e
// Scenario: An agent's RT edit waits in pending changes
//   Given the app is open with an RT plan and an agent is connected
//   When the agent sets a beam's couch angle with set_beam_angle
//   Then the edit is in pending changes, labelled as from the agent and the tool
//   And nothing is written to disk
#[test]
#[ignore = "e2e"]
fn agent_rt_edit_lands_in_pending_changes() {
    let dir = TempDir::new("agent-rt-tool");
    let patient = dir.0.join("patient");
    test_corpus::write_files(test_corpus::structure_session(DEFAULT_SEED), &patient).unwrap();
    let session = open();
    session.open_paths(vec![patient.clone()]);
    let mut agent = connect_and_allow(&session, link(&dir.0));
    let window = session.window();
    let plan_path = patient.join("plans").join("photon.dcm");
    let on_disk = std::fs::read(&plan_path).unwrap();
    let plan = session
        .workspace()
        .files()
        .iter()
        .find(|open| open.location.file_name() == "photon.dcm")
        .expect("the photon plan is open")
        .id
        .0;

    // When the agent sets the couch angle of the plan's second beam.
    agent.send_call(
        "set_beam_angle",
        json!({ "file_id": plan, "beam": 2, "angle": "couch", "value": 5 }),
    );
    let reply = agent.reply_taking_events(window);
    let result = reply.outcome.expect("the call is answered");
    assert_eq!(result["isError"], false, "{result}");
    let data = &result["structuredContent"]["data"];
    assert_eq!(data["tool"], "set_beam_angle");
    assert_eq!(data["source"], "Agent");
    assert_eq!(data["written_to_disk"], false);
    assert_eq!(data["changes"][0]["new"]["source"], "file_content");

    // Then it is one pending command from the agent, named with the tool,
    // and its card says so.
    let workspace = session.workspace();
    let pending = workspace.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tool.as_deref(), Some("set_beam_angle"));
    let cards = window.get_pending_cards();
    assert_eq!(cards.row_count(), 1);
    let card = cards.row_data(0).unwrap();
    assert_eq!(card.badge, "AGENT");
    assert!(card.agent);
    assert_eq!(card.tool, "set_beam_angle");
    // Pending changes are in the inspector, which folds to its rail at the
    // minimum window (bug 1035): one pixel wider shows it.
    slint::ComponentHandle::window(window).set_size(slint::LogicalSize::new(1025.0, 700.0));
    assert_eq!(
        find(window, "Agent tool").accessible_value().as_deref(),
        Some("set_beam_angle")
    );

    // And nothing is written to disk.
    assert_eq!(std::fs::read(&plan_path).unwrap(), on_disk);
}
