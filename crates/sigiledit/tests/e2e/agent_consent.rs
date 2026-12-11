// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of requirement 12.1's `@e2e` scenario, *The first
//! connection asks for consent* (#609), driven through the window at the
//! minimum window, 1024 × 700, in both themes: agent access is turned on in
//! Tools › Agent Access (MCP)…, an agent connects through the bridge, and
//! the user chooses *Deny* or *Allow* in the prompt.
//!
//! The bridge reaches the app over a socket (macOS, Linux) or named pipe
//! (Windows) of the test's own; where a sandbox refuses to make a Unix
//! socket, over an in-memory link, which carries the same lines.
//!
//! Both are `#[ignore = "e2e"]`; run them with
//! `cargo test -p sigiledit --test e2e -- --include-ignored agent_consent::`.

use std::cell::Cell;
use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use i_slint_backend_testing::ElementHandle;
use serde_json::{Value, json};
use sigiledit::Session;
use sigiledit::agent::local_transport;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit::ui::{AppWindow, ThemeChoice};
use sigiledit_mcp::Transport;
use sigiledit_mcp::bridge;
use sigiledit_mcp::protocol::{NO_CONSENT, Request, Response};
use sigiledit_mcp::transport;
use sigiledit_mcp::transport::memory::{MemoryStream, MemoryTransport};
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The sentence 12.1 requires the prompt to state.
const PROVIDER_SENTENCE: &str = "Tag values the agent reads are sent to its model provider";

/// A folder of its own for one test, removed when dropped.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The link the bridge and the app use in `test`: the test's own socket or
/// pipe, or an in-memory link where Unix sockets are refused.
fn link(test: &str) -> (TempDir, Arc<dyn Transport>) {
    let dir = std::env::temp_dir().join(format!("sigiledit-e2e-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let transport: Arc<dyn Transport> = if sockets_refused() {
        eprintln!("this machine refuses Unix sockets: an in-memory link stands in");
        Arc::new(MemoryTransport::new())
    } else if cfg!(windows) {
        local_transport(dir.join("agent").join(sigiledit_mcp::pipe_name::NAME_FILE))
    } else {
        local_transport(dir.join("agent").join("mcp.sock"))
    };
    (TempDir(dir), transport)
}

/// Whether this machine refuses to make a Unix socket, as some sandboxes
/// do (`EPERM`).
fn sockets_refused() -> bool {
    #[cfg(unix)]
    {
        std::os::unix::net::UnixDatagram::unbound()
            .err()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn open() -> Session {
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
    session
}

fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

fn exists(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

fn click(window: &AppWindow, label: &str) {
    slint::platform::update_timers_and_animations();
    find(window, label).mock_single_click(PointerEventButton::Left);
}

/// The bridge on a stdin and stdout the test holds, its replies read on a
/// thread.
struct Agent {
    stdin: MemoryStream,
    replies: mpsc::Receiver<Option<Response>>,
}

impl Agent {
    fn start(transport: Arc<dyn Transport>) -> Self {
        let (stdin, input) = MemoryStream::pair();
        let (output, stdout) = MemoryStream::pair();
        std::thread::spawn(move || {
            let _ = bridge::run(Some(&*transport), BufReader::new(input), output);
        });
        let (sender, replies) = mpsc::channel();
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            while let Ok(Some(line)) = transport::read_line(&mut stdout) {
                let _ = sender.send(Response::parse(&line));
            }
            let _ = sender.send(None);
        });
        Self { stdin, replies }
    }

    fn send(&mut self, request: &Request) {
        writeln!(self.stdin, "{}", request.to_line()).unwrap();
    }

    fn reply(&self) -> Response {
        self.replies
            .recv_timeout(Duration::from_secs(10))
            .expect("a reply within 10 s")
            .expect("a JSON-RPC response")
    }

    /// Whether no reply comes within a moment.
    fn quiet(&self) -> bool {
        self.replies
            .recv_timeout(Duration::from_millis(300))
            .is_err()
    }
}

fn initialize() -> Request {
    Request::call(
        1,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": "Test Agent" } }),
    )
}

fn ping(id: i64) -> Request {
    Request::call(id, "tools/call", json!({ "name": "ping", "arguments": {} }))
}

/// Takes the server's events, as the event loop does, until `done`.
fn wait_for(window: &AppWindow, done: impl Fn(&AppWindow) -> bool) {
    for _ in 0..500 {
        window.invoke_agent_arrived();
        if done(window) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the server's events did not arrive");
}

/// Turns agent access on in Tools › Agent Access (MCP)…, as the user does.
fn turn_on(window: &AppWindow) {
    assert_eq!(window.get_agent_status(), "Agent: off");
    window.invoke_agent_access_requested();
    click(window, "Agent access");
    assert_eq!(window.get_agent_status(), "Agent: on");
    click(window, "Done");
    assert!(!window.get_agent_access_open());
}

/// An agent connects: the prompt shows the title, the client's name and
/// the model-provider sentence, inside the 1024 × 700 window, and a tool
/// call sent meanwhile gets no answer.
fn connect_and_check_the_prompt(window: &AppWindow, agent: &mut Agent) {
    agent.send(&initialize());
    assert!(
        agent.reply().outcome.is_ok(),
        "initialize carries no tag data"
    );
    wait_for(window, |window| window.get_agent_consent_open());
    slint::platform::update_timers_and_animations();
    assert!(exists(window, "Allow an agent to connect?"));
    assert_eq!(
        find(window, "Consent subtitle")
            .accessible_value()
            .as_deref(),
        Some("Test Agent is connecting through sigiledit-mcp on this computer.")
    );
    let warning = find(window, "Consent warning")
        .accessible_value()
        .unwrap_or_default();
    assert!(warning.starts_with(PROVIDER_SENTENCE), "{warning}");
    for label in [
        "Allow an agent to connect?",
        "Consent warning",
        "Deny",
        "Allow",
    ] {
        let element = find(window, label);
        let (at, size) = (element.absolute_position(), element.size());
        assert!(size.width > 0.0, "{label}");
        assert!(at.x + size.width <= 1024.0, "{label}");
        assert!(at.y + size.height <= 700.0, "{label}");
    }
    agent.send(&ping(2));
    assert!(
        agent.quiet(),
        "no tool call is answered before the user consents"
    );
}

// @req-12.1 @e2e: The first connection asks for consent; when the user
// declines, the connection is closed and the tool call refused.
#[test]
#[ignore = "e2e"]
fn declining_consent_closes_the_connection_and_refuses_the_call() {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (_dir, transport) = link(&format!("deny-{theme:?}"));
        let session = open();
        let window = session.window();
        window.invoke_choose_theme(theme);
        session.agent().set_transport(transport.clone());
        turn_on(window);

        let mut agent = Agent::start(transport);
        connect_and_check_the_prompt(window, &mut agent);
        click(window, "Deny");
        assert!(!window.get_agent_consent_open());
        let refused = agent.reply();
        assert_eq!(refused.id, Value::from(2));
        assert_eq!(refused.outcome.unwrap_err().code, NO_CONSENT);
        // The connection is closed: every later call is refused by the
        // bridge.
        agent.send(&ping(3));
        let later = agent.reply();
        assert_eq!(later.id, Value::from(3));
        assert_eq!(later.outcome.unwrap_err().code, NO_CONSENT);
        assert_eq!(window.get_agent_status(), "Agent: on");
        assert!(session.agent().prompts().is_empty());
    }
}

// @req-12.1 @e2e: after Allow, the call waiting is answered, and the
// status bar reads *Agent: connected*.
#[test]
#[ignore = "e2e"]
fn allowing_answers_the_call_and_the_status_bar_shows_connected() {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (_dir, transport) = link(&format!("allow-{theme:?}"));
        let session = open();
        let window = session.window();
        window.invoke_choose_theme(theme);
        session.agent().set_transport(transport.clone());
        turn_on(window);

        let mut agent = Agent::start(transport);
        connect_and_check_the_prompt(window, &mut agent);
        click(window, "Allow");
        let pong = agent.reply();
        assert_eq!(pong.id, Value::from(2));
        assert_eq!(pong.outcome.unwrap()["content"][0]["text"], "pong");
        wait_for(window, |window| {
            window.get_agent_status() == "Agent: connected"
        });
        slint::platform::update_timers_and_animations();
        let status = find(window, "Agent status");
        assert_eq!(
            status.accessible_value().as_deref(),
            Some("Agent: connected")
        );
        assert!(status.absolute_position().x + status.size().width <= 1024.0);
        assert!(!window.get_agent_consent_open());
    }
}
