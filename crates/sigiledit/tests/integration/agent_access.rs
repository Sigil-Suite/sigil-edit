// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of requirement 12.1, agent access: the two
//! `@integration` scenarios of requirement #609, *Agent access is off by
//! default* and *The bridge is local and stdio only*, driven through the
//! app's public API and the `sigiledit-mcp` bridge, headless.
//!
//! The bridge is run as the program runs it, on a stdin and stdout the test
//! writes and reads, and reaches the app over a socket (macOS, Linux) or
//! named pipe (Windows) of the test's own, in place of the user's.
//!
//! Another account cannot be created on a test machine, so *another user
//! cannot open it* is checked through what keeps other users out: on
//! macOS and Linux the socket's folder is `0700` and the socket `0600`, and
//! on Windows the pipe's access list allows the user's own account alone
//! (the unit test `agent::pipe::tests::the_pipe_lets_in_the_user_alone`).
//!
//! Some sandboxes refuse to make any Unix socket. There the socket test
//! says so and checks the rest only; the pull request's Linux, macOS and
//! Windows jobs run it whole.

use std::cell::Cell;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sigiledit::Session;
use sigiledit::agent::{AgentState, local_transport};
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::{SettingsStore, SharedSettings};
use sigiledit_mcp::Transport;
use sigiledit_mcp::bridge::{self, NOT_RUNNING_MESSAGE};
use sigiledit_mcp::protocol::{NOT_RUNNING, Request, Response};
use sigiledit_mcp::transport::{self, memory::MemoryStream};
use slint::{ComponentHandle, LogicalSize};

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
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The test's own endpoint in `dir`: a socket, or on Windows the file the
/// app writes its pipe's random name to.
fn endpoint(dir: &TempDir) -> PathBuf {
    if cfg!(windows) {
        dir.0
            .join("agent")
            .join(sigiledit_mcp::pipe_name::NAME_FILE)
    } else {
        dir.0.join("agent").join("mcp.sock")
    }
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

/// A headless workspace on `settings`, 1024 × 700.
fn open(settings: SharedSettings) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let session = sigiledit::build_session(
        settings,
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

/// The bridge, running as the program does, on a stdin and stdout the
/// test holds.
struct Bridge {
    stdin: MemoryStream,
    stdout: BufReader<MemoryStream>,
    running: Option<std::thread::JoinHandle<()>>,
}

impl Bridge {
    fn start(transport: Arc<dyn Transport>) -> Self {
        let (stdin, input) = MemoryStream::pair();
        let (output, stdout) = MemoryStream::pair();
        let running = std::thread::spawn(move || {
            bridge::run(Some(&*transport), BufReader::new(input), output).unwrap();
        });
        Self {
            stdin,
            stdout: BufReader::new(stdout),
            running: Some(running),
        }
    }

    fn send(&mut self, request: &Request) {
        writeln!(self.stdin, "{}", request.to_line()).unwrap();
    }

    fn reply(&mut self) -> Response {
        let line = transport::read_line(&mut self.stdout)
            .unwrap()
            .expect("a reply");
        Response::parse(&line).expect("a JSON-RPC response")
    }

    /// Closes stdin, as the agent does when it is done, and waits for the
    /// bridge to end.
    fn finish(mut self) {
        let (closed, _) = MemoryStream::pair();
        drop(std::mem::replace(&mut self.stdin, closed));
        self.running.take().unwrap().join().unwrap();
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
fn wait_for(session: &Session, done: impl Fn(&Session) -> bool) {
    for _ in 0..500 {
        session.window().invoke_agent_arrived();
        if done(session) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the server's events did not arrive");
}

// @req-12.1 @integration: Agent access is off by default. Given a fresh
// installation, when an agent starts the sigiledit-mcp bridge, then the
// bridge reports that agent access is turned off, and no tool call
// succeeds.
#[test]
fn agent_access_is_off_by_default() {
    let dir = TempDir::new("agent-off");
    // A fresh installation: no settings file yet.
    let store = SettingsStore::new(dir.0.join("SigilEdit").join("settings.json"));
    let settings = SharedSettings::load(Some(store));
    assert!(!settings.get().agent_access);
    let session = open(settings);
    let access = session.agent();
    let transport: Arc<dyn Transport> = if sockets_refused() {
        eprintln!("this machine refuses Unix sockets: the bridge tries an in-memory link");
        Arc::new(sigiledit_mcp::transport::memory::MemoryTransport::new())
    } else {
        local_transport(endpoint(&dir))
    };
    access.set_transport(transport.clone());
    assert_eq!(access.state(), AgentState::Off);
    assert_eq!(session.window().get_agent_status(), "Agent: off");
    assert!(transport.connect().is_err(), "SigilEdit is not listening");

    let mut bridge = Bridge::start(transport);
    for request in [
        initialize(),
        Request::call(2, "tools/list", Value::Null),
        ping(3),
        Request::call(
            4,
            "tools/call",
            json!({ "name": "get_tags", "arguments": { "path": "/x" } }),
        ),
    ] {
        bridge.send(&request);
        let reply = bridge.reply();
        assert_eq!(Some(reply.id.clone()), request.id);
        let error = reply.outcome.expect_err("no request succeeds");
        assert_eq!(error.code, NOT_RUNNING);
        assert_eq!(error.message, NOT_RUNNING_MESSAGE);
        assert!(error.message.starts_with("Agent access is turned off"));
    }
    bridge.finish();
    // Nothing was asked of the user.
    assert!(access.prompts().is_empty());
    assert!(!session.window().get_agent_consent_open());
}

// @req-12.1 @integration: The bridge is local and stdio only. Given agent
// access is on and the app is running, the app listens on no TCP or HTTP
// port; the bridge speaks MCP over stdio and reaches the app through a
// local socket or named pipe; and another user account on the same machine
// cannot open that socket or pipe.
#[test]
fn the_bridge_is_local_and_stdio_only() {
    let dir = TempDir::new("agent-local");
    let session = open(SharedSettings::load(None));
    let access = session.agent();
    let endpoint = endpoint(&dir);
    access.set_transport(local_transport(endpoint.clone()));
    access.set_access(true);
    assert_no_tcp_listener();
    if sockets_refused() {
        eprintln!(
            "skipped the socket: this machine refuses to make a Unix socket ({})",
            access.error()
        );
        return;
    }
    assert_eq!(access.error(), "");
    assert_eq!(access.state(), AgentState::On);
    assert_eq!(session.window().get_agent_status(), "Agent: on");
    assert_user_only(&endpoint);

    // MCP over stdio, through the bridge, to the app.
    let mut bridge = Bridge::start(local_transport(endpoint.clone()));
    bridge.send(&initialize());
    let initialized = bridge.reply().outcome.expect("initialize is answered");
    assert_eq!(initialized["serverInfo"]["name"], "sigiledit");
    wait_for(&session, |session| {
        session.window().get_agent_consent_open()
    });
    assert_eq!(session.window().get_agent_consent_client(), "Test Agent");
    session.window().invoke_agent_allow();
    bridge.send(&ping(2));
    let pong = bridge.reply();
    assert_eq!(pong.id, Value::from(2));
    assert_eq!(pong.outcome.unwrap()["content"][0]["text"], "pong");
    wait_for(&session, |session| {
        session.window().get_agent_status() == "Agent: connected"
    });
    assert_no_tcp_listener();
    bridge.finish();
    wait_for(&session, |session| {
        session.window().get_agent_status() == "Agent: on"
    });

    // Turning access off stops listening, and removes the socket.
    access.set_access(false);
    assert!(local_transport(endpoint.clone()).connect().is_err());
    // The socket, or the pipe's name file, is removed.
    assert!(!endpoint.exists());
}

/// Only the user's account can open the endpoint: on macOS and Linux, the
/// socket's folder is `0700` and the socket `0600`. On Windows the pipe's
/// access list is checked by `agent::pipe`'s unit test; here, that the
/// name file at `path` names a random pipe, which opens for its own user.
fn assert_user_only(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let socket = std::fs::metadata(path).unwrap();
        assert!(socket.file_type().is_socket());
        assert_eq!(socket.permissions().mode() & 0o777, 0o600);
        let folder = std::fs::metadata(path.parent().unwrap()).unwrap();
        assert_eq!(folder.permissions().mode() & 0o777, 0o700);
    }
    #[cfg(windows)]
    {
        let name = sigiledit_mcp::pipe_name::NameFile::new(path)
            .read()
            .expect("the pipe's name is written");
        assert!(sigiledit_mcp::pipe_name::is_pipe_name(&name), "{name}");
        assert!(sigiledit_mcp::Endpoint::new(name).connect().is_ok());
    }
}

/// This process listens on no TCP port: on Linux, none of its sockets is a
/// listening TCP socket in `/proc/net/tcp` or `tcp6`. Elsewhere the source
/// check below stands for it.
fn assert_no_tcp_listener() {
    #[cfg(target_os = "linux")]
    {
        let mine: Vec<String> = std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
            .filter_map(|link| {
                let link = link.to_string_lossy().into_owned();
                Some(link.strip_prefix("socket:[")?.strip_suffix(']')?.to_owned())
            })
            .collect();
        for table in ["/proc/self/net/tcp", "/proc/self/net/tcp6"] {
            let Ok(text) = std::fs::read_to_string(table) else {
                continue;
            };
            for line in text.lines().skip(1) {
                let fields: Vec<&str> = line.split_whitespace().collect();
                // `st` 0A is LISTEN; the inode is the tenth field.
                if fields.get(3) == Some(&"0A")
                    && fields.get(9).is_some_and(|i| mine.iter().any(|m| m == i))
                {
                    panic!("this process listens on TCP: {line}");
                }
            }
        }
    }
}

// @req-12.1 @integration: neither the app nor the bridge holds network
// code: no TCP or UDP socket, so no HTTP listener and no remote access.
#[test]
fn the_app_and_the_bridge_have_no_network_code() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for source in [
        crates.join("sigiledit").join("src"),
        crates.join("sigiledit-mcp").join("src"),
    ] {
        collect(&source, &mut files);
    }
    assert!(files.len() > 20, "the sources are read");
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for network in ["std::net", "TcpListener", "TcpStream", "UdpSocket"] {
            assert!(!text.contains(network), "{} uses {network}", file.display());
        }
    }
}

/// The `.rs` files under `folder`.
fn collect(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}
