// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `sigiledit-mcp` program's work: MCP over stdio, passed on to the
//! running app (12.1).
//!
//! The bridge copies each line the agent writes to its input to the app,
//! and each line the app replies with to its output. It reads and changes
//! nothing itself.
//!
//! - When no SigilEdit is listening, it starts SigilEdit's core headless,
//!   without a window (12.9): the `sigiledit` program found beside the
//!   bridge, or named by [`APP_ENV`], with [`HEADLESS_FLAG`]
//!   ([`connect_or_start`]). The bridge then connects to it as to the app.
//!   It never starts one while the app is listening: that connection is
//!   tried first, and succeeds. A core started while the app is open
//!   without listening ends at once, and the app's window takes the socket
//!   or pipe over as soon as it is free.
//! - When it still cannot reach the app, because SigilEdit cannot be found
//!   or agent access is off (neither the app nor the headless core listens
//!   while it is off), it answers every request with
//!   [`NOT_RUNNING_MESSAGE`] until its input ends. So no tool call
//!   succeeds.
//! - When the app closes the connection, as after *Deny*, the requests it
//!   left unanswered, and every later one, are answered with
//!   [`CLOSED_MESSAGE`].

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

use crate::protocol::{self, NO_CONSENT, NOT_RUNNING, Response};
use crate::transport::{self, Stream, Transport};

/// The answer to every request while SigilEdit cannot be reached.
pub const NOT_RUNNING_MESSAGE: &str = "Agent access is turned off, or SigilEdit could not be \
     started. Turn agent access on in SigilEdit, in Tools › Agent Access (MCP)…; the bridge then \
     starts SigilEdit headless, without its window, when it is not running.";

/// The environment variable that names the `sigiledit` program the bridge
/// starts headless, in place of the one beside the bridge.
pub const APP_ENV: &str = "SIGILEDIT_APP";

/// The argument that starts `sigiledit` headless: its core, with no
/// window, serving agents until the last connection closes (12.9).
pub const HEADLESS_FLAG: &str = "--headless-agent";

/// How many times the bridge tries to connect after starting SigilEdit
/// headless, [`RETRY_DELAY`] apart.
pub const RETRIES: usize = 50;

/// How long the bridge waits between tries.
pub const RETRY_DELAY: Duration = Duration::from_millis(100);

/// The `sigiledit` program's file name on this system.
pub fn app_file_name() -> &'static str {
    if cfg!(windows) {
        "sigiledit.exe"
    } else {
        "sigiledit"
    }
}

/// The `sigiledit` program to start headless: the one `env` names
/// ([`APP_ENV`]), when it names one; otherwise the one beside `bridge`,
/// the bridge's own path, when `exists` says it is there. `None` when
/// there is none, so nothing is started.
pub fn locate_app(
    env: Option<OsString>,
    bridge: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(named) = env.filter(|named| !named.is_empty()) {
        let named = PathBuf::from(named);
        return exists(&named).then_some(named);
    }
    let beside = bridge?.parent()?.join(app_file_name());
    exists(&beside).then_some(beside)
}

/// What starts SigilEdit headless.
pub trait Starter {
    /// Starts it, without waiting for it.
    fn start(&self) -> io::Result<()>;
}

/// Starts the `sigiledit` program at a path with [`HEADLESS_FLAG`], with
/// no input, output or console window of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppStarter {
    app: PathBuf,
}

impl AppStarter {
    /// Starts the program at `app`.
    pub fn new(app: PathBuf) -> Self {
        Self { app }
    }

    /// The program found as [`locate_app`] finds it for this process;
    /// `None` when there is none.
    pub fn for_this_bridge() -> Option<Self> {
        let bridge = std::env::current_exe().ok();
        locate_app(std::env::var_os(APP_ENV), bridge.as_deref(), Path::is_file).map(Self::new)
    }

    /// The program's path.
    pub fn app(&self) -> &Path {
        &self.app
    }
}

impl Starter for AppStarter {
    fn start(&self) -> io::Result<()> {
        let mut command = std::process::Command::new(&self.app);
        command
            .arg(HEADLESS_FLAG)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: no console
            // window, and not ended with the agent's console.
            command.creation_flags(0x0000_0008 | 0x0000_0200);
        }
        command.spawn().map(drop)
    }
}

/// Connects to SigilEdit with `connect`. When nothing listens, starts it
/// headless with `starter`, when there is one, and tries `retries` more
/// times, `delay` apart: the app's core takes a moment to listen. `None`
/// when no connection was made; a headless core that does not listen, as
/// while agent access is off, ends on its own.
pub fn connect_or_start(
    connect: &dyn Fn() -> io::Result<(Stream, Stream)>,
    starter: Option<&dyn Starter>,
    retries: usize,
    delay: Duration,
) -> Option<(Stream, Stream)> {
    if let Ok(pair) = connect() {
        return Some(pair);
    }
    starter?.start().ok()?;
    for _ in 0..retries {
        std::thread::sleep(delay);
        if let Ok(pair) = connect() {
            return Some(pair);
        }
    }
    None
}

/// The answer to requests SigilEdit left unanswered when it closed the
/// connection.
pub const CLOSED_MESSAGE: &str = "SigilEdit closed the connection: the user chose Deny, \
     agent access was turned off, or SigilEdit quit.";

/// The connection's state, shared by the bridge's two threads.
struct State {
    connected: bool,
    /// The ids of the calls passed on and not answered yet.
    unanswered: Vec<Value>,
}

/// Runs the bridge: the agent's lines from `input` to the app over
/// `transport` (or `None`, when there is nowhere to reach it), and the
/// app's replies to `output`, until `input` ends.
pub fn run<R: BufRead, W: Write + Send>(
    transport: Option<&dyn Transport>,
    input: R,
    output: W,
) -> io::Result<()> {
    let pair = transport.and_then(|transport| transport::connect_pair(transport).ok());
    run_connected(pair, input, output)
}

/// [`run`] over the connection `pair` already made: its requests stream
/// and its replies stream, or `None` when none could be made.
pub fn run_connected<R: BufRead, W: Write + Send>(
    pair: Option<(Stream, Stream)>,
    input: R,
    output: W,
) -> io::Result<()> {
    let output = Mutex::new(output);
    let answer = |id: Value, code: i64, message: &str| -> io::Result<()> {
        let mut output = output.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(output, "{}", Response::error(id, code, message).to_line())?;
        output.flush()
    };
    let Some((mut requests, replies)) = pair else {
        for line in input.lines() {
            if let Some(id) = protocol::call_id(&line?) {
                answer(id, NOT_RUNNING, NOT_RUNNING_MESSAGE)?;
            }
        }
        return Ok(());
    };

    let state = Mutex::new(State {
        connected: true,
        unanswered: Vec::new(),
    });
    let lock = || state.lock().unwrap_or_else(|e| e.into_inner());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut replies = BufReader::new(replies);
            while let Ok(Some(line)) = transport::read_line(&mut replies) {
                if let Some(reply) = Response::parse(&line) {
                    lock().answered(&reply.id);
                }
                let mut output = output.lock().unwrap_or_else(|e| e.into_inner());
                if writeln!(output, "{line}")
                    .and_then(|()| output.flush())
                    .is_err()
                {
                    break;
                }
            }
            let left = {
                let mut state = lock();
                state.connected = false;
                std::mem::take(&mut state.unanswered)
            };
            for id in left {
                let _ = answer(id, NO_CONSENT, CLOSED_MESSAGE);
            }
        });

        for line in input.lines() {
            let Ok(line) = line else { break };
            let id = protocol::call_id(&line);
            {
                let mut state = lock();
                if state.connected {
                    state.unanswered.extend(id.clone());
                    drop(state);
                    if writeln!(requests, "{line}")
                        .and_then(|()| requests.flush())
                        .is_ok()
                    {
                        continue;
                    }
                    let mut state = lock();
                    state.connected = false;
                    if let Some(id) = &id {
                        state.answered(id);
                    }
                } else if id.is_none() {
                    continue;
                }
            }
            if let Some(id) = id
                && answer(id, NO_CONSENT, CLOSED_MESSAGE).is_err()
            {
                break;
            }
        }
        // Tells the app the agent is done; it then closes the replies.
        drop(requests);
    });
    Ok(())
}

impl State {
    /// The call `id` was answered, or will be by the bridge.
    fn answered(&mut self, id: &Value) {
        if let Some(at) = self.unanswered.iter().position(|known| known == id) {
            self.unanswered.remove(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handler::tests::FakeContext;
    use crate::protocol::{ACCESS_OFF, Request};
    use crate::registry::ToolRegistry;
    use crate::server::{Server, ServerEvent};
    use crate::transport::memory::{MemoryStream, MemoryTransport};
    use serde_json::json;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    fn lines(requests: &[Request]) -> String {
        requests
            .iter()
            .map(|request| request.to_line() + "\n")
            .collect()
    }

    fn replies(output: &[u8]) -> Vec<Response> {
        String::from_utf8_lossy(output)
            .lines()
            .map(|line| Response::parse(line).unwrap())
            .collect()
    }

    fn initialize() -> Request {
        Request::call(
            1,
            "initialize",
            json!({ "clientInfo": { "name": "Test Agent" } }),
        )
    }

    fn ping(id: i64) -> Request {
        Request::call(id, "tools/call", json!({ "name": "ping" }))
    }

    // @req-12.1 @unit: with nothing listening, every request is refused
    // with the message that access is off or SigilEdit is not running.
    #[test]
    fn with_nothing_listening_every_request_is_refused() {
        let input = lines(&[
            initialize(),
            Request {
                id: None,
                method: "notifications/initialized".to_owned(),
                params: Value::Null,
            },
            ping(2),
        ]);
        for transport in [Some(&MemoryTransport::new() as &dyn Transport), None] {
            let mut output = Vec::new();
            run(transport, input.as_bytes(), &mut output).unwrap();
            let replies = replies(&output);
            assert_eq!(replies.len(), 2, "the notification needs no answer");
            for reply in replies {
                let error = reply.outcome.unwrap_err();
                assert_eq!(error.code, NOT_RUNNING);
                assert_eq!(error.message, NOT_RUNNING_MESSAGE);
            }
        }
    }

    /// Starts a server on a memory link with `context`, with its consent
    /// prompts sent to the returned channel.
    fn serve(context: FakeContext) -> (MemoryTransport, Server, mpsc::Receiver<ServerEvent>) {
        let transport = MemoryTransport::new();
        let (server, events) = serve_on(transport.clone(), context);
        (transport, server, events)
    }

    /// [`serve`] on `transport`.
    fn serve_on(
        transport: MemoryTransport,
        context: FakeContext,
    ) -> (Server, mpsc::Receiver<ServerEvent>) {
        let (sender, events) = mpsc::channel();
        let sender = Mutex::new(sender);
        let server = Server::start(
            Arc::new(transport.clone()),
            Arc::new(context),
            Arc::new(ToolRegistry::with_builtins()),
            Arc::new(move |event| {
                let _ = sender.lock().unwrap().send(event);
            }),
        )
        .unwrap();
        (server, events)
    }

    /// A starter that counts its starts, and starts the server `serve`
    /// gives, on `link`, when `serves`.
    struct FakeStarter {
        starts: std::sync::atomic::AtomicUsize,
        fails: bool,
        serves: Option<(MemoryTransport, Mutex<Option<Server>>)>,
    }

    impl Starter for FakeStarter {
        fn start(&self) -> io::Result<()> {
            self.starts
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.fails {
                return Err(io::Error::new(io::ErrorKind::NotFound, "no app"));
            }
            if let Some((link, server)) = &self.serves {
                let (started, _) = serve_on(
                    link.clone(),
                    FakeContext {
                        on: true,
                        clients: vec!["Test Agent".to_owned()],
                        headless: true,
                        ..FakeContext::default()
                    },
                );
                *server.lock().unwrap() = Some(started);
            }
            Ok(())
        }
    }

    fn starter(fails: bool, serves: Option<MemoryTransport>) -> FakeStarter {
        FakeStarter {
            starts: Default::default(),
            fails,
            serves: serves.map(|link| (link, Mutex::new(None))),
        }
    }

    // @req-12.9 @unit: with the app listening, the bridge connects to it
    // and starts nothing.
    #[test]
    fn with_the_app_listening_nothing_is_started() {
        let (transport, _server, _events) = serve(FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        });
        let starter = starter(false, None);
        let connect = || transport::connect_pair(&transport);
        let pair = connect_or_start(&connect, Some(&starter), 3, Duration::ZERO);
        assert!(pair.is_some());
        assert_eq!(starter.starts.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    // @req-12.9 @unit: with nothing listening, the bridge starts the app's
    // core headless once and retries until it listens; the calls then pass
    // through to it.
    #[test]
    fn with_nothing_listening_the_core_is_started_and_reached() {
        let link = MemoryTransport::new();
        let starter = starter(false, Some(link.clone()));
        let connect = || transport::connect_pair(&link);
        let pair = connect_or_start(&connect, Some(&starter), 5, Duration::from_millis(1));
        assert_eq!(starter.starts.load(std::sync::atomic::Ordering::SeqCst), 1);
        let mut output = Vec::new();
        let input = lines(&[initialize(), ping(2)]);
        run_connected(pair, input.as_bytes(), &mut output).unwrap();
        let replies = replies(&output);
        assert_eq!(replies[1].outcome, Ok(protocol::text_result("pong")));
    }

    // @req-12.9 @unit: when SigilEdit cannot be found or started, or its
    // core never listens (agent access off), the bridge gives up after its
    // tries and answers every request as before.
    #[test]
    fn when_nothing_can_be_started_every_request_is_refused() {
        let link = MemoryTransport::new();
        let connect = || transport::connect_pair(&link);
        assert!(connect_or_start(&connect, None, 3, Duration::ZERO).is_none());
        let failing = starter(true, None);
        assert!(connect_or_start(&connect, Some(&failing), 3, Duration::ZERO).is_none());
        assert_eq!(failing.starts.load(std::sync::atomic::Ordering::SeqCst), 1);
        let silent = starter(false, None);
        assert!(connect_or_start(&connect, Some(&silent), 3, Duration::ZERO).is_none());
        let mut output = Vec::new();
        run_connected(None, lines(&[ping(2)]).as_bytes(), &mut output).unwrap();
        let error = replies(&output)[0].outcome.clone().unwrap_err();
        assert_eq!(error.code, NOT_RUNNING);
        assert_eq!(error.message, NOT_RUNNING_MESSAGE);
    }

    // @req-12.9 @unit: the app is the one SIGILEDIT_APP names, or else the
    // one beside the bridge; none when neither is there.
    #[test]
    fn the_app_is_found_by_the_variable_or_beside_the_bridge() {
        let folder = std::env::temp_dir().join("bridge-folder");
        let bridge = folder.join("sigiledit-mcp");
        let beside = folder.join(app_file_name());
        let named = std::env::temp_dir().join("elsewhere").join("sigiledit");
        let everywhere = |_: &Path| true;
        let nowhere = |_: &Path| false;
        assert_eq!(
            locate_app(Some(named.clone().into()), Some(&bridge), everywhere),
            Some(named.clone())
        );
        assert_eq!(
            locate_app(
                Some(named.clone().into()),
                Some(&bridge),
                |path: &Path| path != named
            ),
            None,
            "a variable naming nothing starts nothing"
        );
        assert_eq!(
            locate_app(None, Some(&bridge), everywhere),
            Some(beside.clone())
        );
        assert_eq!(
            locate_app(Some(OsString::new()), Some(&bridge), everywhere),
            Some(beside)
        );
        assert_eq!(locate_app(None, Some(&bridge), nowhere), None);
        assert_eq!(locate_app(None, None, everywhere), None);
        assert_eq!(
            AppStarter::new(named.clone()).app(),
            named.as_path(),
            "the starter starts what was found"
        );
    }

    // @req-12.1 @unit: the bridge passes requests and replies through.
    #[test]
    fn requests_and_replies_pass_through() {
        let (transport, _server, _events) = serve(FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        });
        let mut output = Vec::new();
        let input = lines(&[initialize(), ping(2)]);
        run(Some(&transport), input.as_bytes(), &mut output).unwrap();
        let replies = replies(&output);
        assert_eq!(replies.len(), 2);
        assert!(replies[0].outcome.is_ok());
        assert_eq!(replies[1].outcome, Ok(protocol::text_result("pong")));
    }

    // @req-12.1 @unit: the app refusing because access is off is passed
    // on as it is.
    #[test]
    fn the_apps_refusal_is_passed_on() {
        let (transport, _server, _events) = serve(FakeContext::default());
        let mut output = Vec::new();
        run(
            Some(&transport),
            lines(&[initialize()]).as_bytes(),
            &mut output,
        )
        .unwrap();
        assert_eq!(
            replies(&output)[0].outcome.as_ref().unwrap_err().code,
            ACCESS_OFF
        );
    }

    // @req-12.1 @unit: after Deny, the call held and every later one are
    // refused, while the agent keeps the bridge open.
    #[test]
    fn after_deny_every_call_is_refused() {
        let (transport, server, events) = serve(FakeContext {
            on: true,
            ..FakeContext::default()
        });
        // The agent's input, written by the test as it goes.
        let (mut agent, input) = MemoryStream::pair();
        let (output_end, mut agent_output) = MemoryStream::pair();
        let bridge = std::thread::spawn(move || {
            run(Some(&transport), BufReader::new(input), output_end).unwrap();
        });
        let mut agent_output = BufReader::new(&mut agent_output);
        let mut read =
            || Response::parse(&transport::read_line(&mut agent_output).unwrap().unwrap()).unwrap();
        write!(agent, "{}", lines(&[initialize()])).unwrap();
        assert!(read().outcome.is_ok());
        let Ok(ServerEvent::AskConsent { connection, .. }) =
            events.recv_timeout(Duration::from_secs(10))
        else {
            panic!("the server asks about the client");
        };
        write!(agent, "{}", lines(&[ping(2)])).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        server.decide(connection, false);
        let refused = read();
        assert_eq!(refused.id, Value::from(2));
        assert_eq!(refused.outcome.unwrap_err().code, NO_CONSENT);
        write!(agent, "{}", lines(&[ping(3)])).unwrap();
        let later = read();
        assert_eq!(later.id, Value::from(3));
        let error = later.outcome.unwrap_err();
        assert_eq!(error.code, NO_CONSENT);
        assert_eq!(error.message, CLOSED_MESSAGE);
        drop(agent);
        bridge.join().unwrap();
    }
}
