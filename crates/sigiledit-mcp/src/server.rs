// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The app's end: listens on a [`Transport`], pairs each client's two
//! streams, and runs each connection through the [`handler`] on threads
//! of its own, so a connection waiting for the user's choice never holds
//! up the app.
//!
//! The server tells the app what it needs through [`ServerEvent`]s: a
//! client to ask the user about, a connection that closed (as soon as the
//! client hangs up, even while one of its tool calls still waits), and that
//! the number of allowed connections changed. The app answers the consent
//! prompt with [`Server::decide`]; after *Deny*, the calls held are
//! refused and the connection is closed. [`Server::stop`] closes every
//! connection and stops listening.
//!
//! [`handler`]: crate::handler

use std::collections::HashMap;
use std::io::{self, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use crate::handler::{Connection, Consent, SessionContext};
use crate::protocol::Response;
use crate::registry::ToolRegistry;
use crate::transport::{self, Half, Stream, Transport};

/// What the server tells the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    /// The connection `connection`'s client, `client`, waits for the
    /// user's choice in the consent prompt.
    AskConsent {
        /// The connection.
        connection: u64,
        /// The client's name.
        client: String,
    },
    /// The connection `connection` closed, whether or not it was asked
    /// about: a prompt for it, and anything it asked for that still waits,
    /// are moot.
    Closed {
        /// The connection.
        connection: u64,
    },
    /// The number of allowed connections changed.
    Changed,
}

/// How the server reaches the app: called on the server's threads.
pub type Notify = Arc<dyn Fn(ServerEvent) + Send + Sync>;

/// What a connection's thread is told.
enum Event {
    Line(String),
    Decide(bool),
    /// The client closed its requests, or the server stops.
    End,
}

/// A connection, as the server keeps it.
struct Open {
    events: Sender<Event>,
    allowed: bool,
}

/// What the server's threads share.
struct Shared {
    transport: Arc<dyn Transport>,
    context: Arc<dyn SessionContext>,
    tools: Arc<ToolRegistry>,
    notify: Notify,
    stopping: AtomicBool,
    /// Streams whose other half has not come yet, by pair token.
    waiting: Mutex<HashMap<String, (Half, BufReader<Stream>)>>,
    open: Mutex<HashMap<u64, Open>>,
}

/// The next connection's id. One counter for every server the process
/// starts, so an id is never reused, even after access is turned off and
/// on again: the app may still hold a closed connection's id.
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// Locks `mutex`, through a poisoning panic.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The most streams waiting for their other half: more are dropped.
const MAX_WAITING: usize = 64;

/// The server: see the module documentation. Dropping it stops it.
pub struct Server {
    shared: Arc<Shared>,
    accepting: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts listening on `transport`, answering with `tools` on the
    /// session `context`, and telling the app through `notify`. Fails when
    /// it cannot listen.
    pub fn start(
        transport: Arc<dyn Transport>,
        context: Arc<dyn SessionContext>,
        tools: Arc<ToolRegistry>,
        notify: Notify,
    ) -> io::Result<Self> {
        let listener = transport.listen()?;
        let shared = Arc::new(Shared {
            transport,
            context,
            tools,
            notify,
            stopping: AtomicBool::new(false),
            waiting: Mutex::default(),
            open: Mutex::default(),
        });
        let accepting = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("sigiledit-mcp accept".to_owned())
                .spawn(move || {
                    loop {
                        let accepted = listener.accept();
                        if shared.stopping.load(Ordering::SeqCst) {
                            break;
                        }
                        match accepted {
                            Ok(stream) => {
                                let shared = shared.clone();
                                let _ = std::thread::Builder::new()
                                    .name("sigiledit-mcp hello".to_owned())
                                    .spawn(move || shared.greet(stream));
                            }
                            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
                        }
                    }
                    // The listener is dropped here, which removes a socket.
                })?
        };
        Ok(Self {
            shared,
            accepting: Some(accepting),
        })
    }

    /// The user chose *Allow* (`allow`) or *Deny* in the prompt for
    /// `connection`.
    pub fn decide(&self, connection: u64, allow: bool) {
        if let Some(open) = lock(&self.shared.open).get(&connection) {
            let _ = open.events.send(Event::Decide(allow));
        }
    }

    /// How many connections the user allowed are open.
    pub fn allowed(&self) -> usize {
        lock(&self.shared.open)
            .values()
            .filter(|open| open.allowed)
            .count()
    }

    /// How many connections are open, allowed or not.
    pub fn connections(&self) -> usize {
        lock(&self.shared.open).len()
    }

    /// Closes every connection and stops listening. Waits until the
    /// listener is closed.
    pub fn stop(&mut self) {
        if self.shared.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        for open in lock(&self.shared.open).values() {
            let _ = open.events.send(Event::End);
        }
        lock(&self.shared.waiting).clear();
        // Wakes the listener, so it sees it is stopping.
        let woken = self.shared.transport.connect().is_ok();
        if let Some(accepting) = self.accepting.take()
            && woken
        {
            let _ = accepting.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Shared {
    /// Reads a new stream's hello, and starts its connection once both
    /// halves have come.
    fn greet(self: Arc<Self>, stream: Stream) {
        let mut reader = BufReader::new(stream);
        let Ok(Some(line)) = transport::read_line(&mut reader) else {
            return;
        };
        let Some((half, pair)) = transport::read_hello(&line) else {
            return;
        };
        let other = {
            let mut waiting = lock(&self.waiting);
            match waiting.remove(&pair) {
                Some((other_half, other)) if other_half != half => Some(other),
                _ => {
                    if waiting.len() < MAX_WAITING {
                        waiting.insert(pair, (half, reader));
                    }
                    return;
                }
            }
        };
        let Some(other) = other else { return };
        let (requests, replies) = match half {
            Half::Requests => (reader, other),
            Half::Replies => (other, reader),
        };
        self.run(requests, replies.into_inner());
    }

    /// Runs one connection on this thread until it closes, with its
    /// requests read on another.
    fn run(self: Arc<Self>, mut requests: BufReader<Stream>, mut replies: Stream) {
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        let id = NEXT_CONNECTION.fetch_add(1, Ordering::SeqCst);
        let (events, received) = mpsc::channel();
        // Whether the app was told the connection closed: once, by the
        // reading thread when the client hangs up, so a tool call that waits
        // (a save waiting for the user) is ended by it, or else as the
        // connection ends.
        let told = Arc::new(AtomicBool::new(false));
        lock(&self.open).insert(
            id,
            Open {
                events: events.clone(),
                allowed: false,
            },
        );
        let reading = {
            let (told, notify) = (told.clone(), self.notify.clone());
            std::thread::Builder::new()
                .name("sigiledit-mcp read".to_owned())
                .spawn(move || {
                    while let Ok(Some(line)) = transport::read_line(&mut requests) {
                        if events.send(Event::Line(line)).is_err() {
                            return;
                        }
                    }
                    if !told.swap(true, Ordering::SeqCst) {
                        notify(ServerEvent::Closed { connection: id });
                    }
                    let _ = events.send(Event::End);
                })
        };
        if reading.is_err() {
            lock(&self.open).remove(&id);
            return;
        }

        let mut connection = Connection::with_id(id);
        while let Ok(event) = received.recv() {
            let (replies_out, close) = match event {
                Event::Line(line) => {
                    let outcome = connection.receive(&line, &*self.context, &self.tools);
                    if let Some(client) = outcome.ask {
                        (self.notify)(ServerEvent::AskConsent {
                            connection: id,
                            client,
                        });
                    }
                    (outcome.replies, false)
                }
                Event::Decide(allow) => {
                    let out = connection.decide(allow, &*self.context, &self.tools);
                    (out, !allow)
                }
                Event::End => (Vec::new(), true),
            };
            if !write(&mut replies, &replies_out) || close {
                break;
            }
            if connection.consent() == Consent::Allowed {
                let changed = lock(&self.open)
                    .get_mut(&id)
                    .is_some_and(|open| !std::mem::replace(&mut open.allowed, true));
                if changed {
                    (self.notify)(ServerEvent::Changed);
                }
            }
        }
        let was_allowed = lock(&self.open)
            .remove(&id)
            .is_some_and(|open| open.allowed);
        // Closing the replies ends the client's connection.
        drop(replies);
        // Every connection's close is told, asked about or not: a prompt
        // for it, and any request it left waiting, are moot.
        if !told.swap(true, Ordering::SeqCst) {
            (self.notify)(ServerEvent::Closed { connection: id });
        }
        if was_allowed {
            (self.notify)(ServerEvent::Changed);
        }
    }
}

/// Writes `responses` to `stream`, a line each; whether it could.
fn write(stream: &mut Stream, responses: &[Response]) -> bool {
    if responses.is_empty() {
        return true;
    }
    let mut text = String::new();
    for response in responses {
        text.push_str(&response.to_line());
        text.push('\n');
    }
    stream
        .write_all(text.as_bytes())
        .and_then(|()| stream.flush())
        .is_ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::handler::tests::FakeContext;
    use crate::protocol::{NO_CONSENT, Request};
    use crate::transport::memory::MemoryTransport;
    use serde_json::{Value, json};
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    /// A client of the server, reading its replies on a thread.
    pub(crate) struct Client {
        requests: Stream,
        replies: Receiver<Option<Response>>,
    }

    impl Client {
        pub(crate) fn connect(transport: &dyn Transport) -> Self {
            let (requests, replies) = transport::connect_pair(transport).unwrap();
            let (sender, received) = mpsc::channel();
            std::thread::spawn(move || {
                let mut replies = BufReader::new(replies);
                while let Ok(Some(line)) = transport::read_line(&mut replies) {
                    let _ = sender.send(Response::parse(&line));
                }
                let _ = sender.send(None);
            });
            Self {
                requests,
                replies: received,
            }
        }

        pub(crate) fn send(&mut self, request: &Request) {
            writeln!(self.requests, "{}", request.to_line()).unwrap();
            self.requests.flush().unwrap();
        }

        /// The next reply; `None` when the connection closed.
        pub(crate) fn reply(&self) -> Option<Response> {
            self.replies
                .recv_timeout(Duration::from_secs(10))
                .expect("a reply or the end within 10 s")
        }

        /// Whether nothing comes within a moment.
        pub(crate) fn quiet(&self) -> bool {
            self.replies
                .recv_timeout(Duration::from_millis(200))
                .is_err()
        }
    }

    pub(crate) fn initialize(id: i64) -> Request {
        Request::call(
            id,
            "initialize",
            json!({ "clientInfo": { "name": "Test Agent" } }),
        )
    }

    pub(crate) fn ping(id: i64) -> Request {
        Request::call(id, "tools/call", json!({ "name": "ping" }))
    }

    fn started(context: FakeContext) -> (MemoryTransport, Server, Receiver<ServerEvent>) {
        let transport = MemoryTransport::new();
        let (sender, events) = mpsc::channel();
        let sender = Mutex::new(sender);
        let server = Server::start(
            Arc::new(transport.clone()),
            Arc::new(context),
            Arc::new(ToolRegistry::with_builtins()),
            Arc::new(move |event| {
                let _ = lock(&sender).send(event);
            }),
        )
        .unwrap();
        (transport, server, events)
    }

    fn next(events: &Receiver<ServerEvent>) -> ServerEvent {
        events.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    // @req-12.1 @unit: a new client is asked about; its call waits,
    // unanswered, until Allow, then runs; the server counts it allowed.
    #[test]
    fn a_call_waits_for_allow() {
        let (transport, server, events) = started(FakeContext {
            on: true,
            ..FakeContext::default()
        });
        let mut client = Client::connect(&transport);
        client.send(&initialize(1));
        assert!(client.reply().unwrap().outcome.is_ok());
        let ServerEvent::AskConsent {
            connection,
            client: name,
        } = next(&events)
        else {
            panic!("the server asks about the client");
        };
        assert_eq!(name, "Test Agent");
        client.send(&ping(2));
        assert!(client.quiet(), "no answer before Allow");
        assert_eq!(server.allowed(), 0);
        assert_eq!(server.connections(), 1);
        server.decide(connection, true);
        let pong = client.reply().unwrap();
        assert_eq!(pong.id, Value::from(2));
        assert!(pong.outcome.is_ok());
        assert_eq!(next(&events), ServerEvent::Changed);
        assert_eq!(server.allowed(), 1);
    }

    // @req-12.1 @unit: Deny refuses the call held and closes the
    // connection.
    #[test]
    fn deny_closes_the_connection() {
        let (transport, server, events) = started(FakeContext {
            on: true,
            ..FakeContext::default()
        });
        let mut client = Client::connect(&transport);
        client.send(&initialize(1));
        client.reply().unwrap();
        let ServerEvent::AskConsent { connection, .. } = next(&events) else {
            panic!("the server asks about the client");
        };
        client.send(&ping(2));
        assert!(client.quiet());
        server.decide(connection, false);
        let refused = client.reply().unwrap();
        assert_eq!(refused.outcome.unwrap_err().code, NO_CONSENT);
        assert_eq!(client.reply(), None, "the connection is closed");
        assert_eq!(next(&events), ServerEvent::Closed { connection });
        assert_eq!(server.connections(), 0);
    }

    // @req-12.1 @unit: a server started after another never gives a
    // connection an id the first one gave, so the app's record of closed
    // connections holds across turning access off and on.
    #[test]
    fn connection_ids_are_not_reused_by_a_new_server() {
        let asked = |events: &Receiver<ServerEvent>| match next(events) {
            ServerEvent::AskConsent { connection, .. } => connection,
            other => panic!("the server asks about the client, not {other:?}"),
        };
        let context = || FakeContext {
            on: true,
            ..FakeContext::default()
        };
        let (transport, mut server, events) = started(context());
        let mut client = Client::connect(&transport);
        client.send(&initialize(1));
        client.reply().unwrap();
        let first = asked(&events);
        server.stop();
        drop(server);

        let (transport, _server, events) = started(context());
        let mut client = Client::connect(&transport);
        client.send(&initialize(1));
        client.reply().unwrap();
        assert_ne!(asked(&events), first);
    }

    // @req-12.1 @unit: stopping closes every connection and stops
    // listening.
    #[test]
    fn stopping_closes_connections_and_listening() {
        let (transport, mut server, events) = started(FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        });
        let mut client = Client::connect(&transport);
        client.send(&initialize(1));
        client.reply().unwrap();
        assert_eq!(next(&events), ServerEvent::Changed);
        assert_eq!(server.allowed(), 1);
        server.stop();
        assert_eq!(client.reply(), None);
        assert!(!transport.is_listening());
        assert!(transport.connect().is_err());
        assert!(matches!(next(&events), ServerEvent::Closed { .. }));
        assert_eq!(next(&events), ServerEvent::Changed);
    }

    // @req-12.7 @unit: a connection that closes is told to the app even
    // when it was never asked about, so what it left waiting can be
    // dropped.
    #[test]
    fn every_close_is_told() {
        let (transport, server, events) = started(FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        });
        let mut client = Client::connect(&transport);
        client.send(&initialize(1));
        client.reply().unwrap();
        assert_eq!(next(&events), ServerEvent::Changed);
        drop(client);
        let ServerEvent::Closed { connection } = next(&events) else {
            panic!("the close is told");
        };
        assert!(connection > 0);
        assert_eq!(next(&events), ServerEvent::Changed);
        assert_eq!(server.connections(), 0);
    }

    // @req-12.1 @unit: the two halves pair in either order, and a stream
    // without a hello is dropped.
    #[test]
    fn halves_pair_in_either_order() {
        let (transport, _server, _events) = started(FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        });
        let mut stray = transport.connect().unwrap();
        writeln!(stray, "hello").unwrap();
        let mut replies = transport.connect().unwrap();
        writeln!(replies, "{}", transport::hello(Half::Replies, "p")).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let mut requests = transport.connect().unwrap();
        writeln!(requests, "{}", transport::hello(Half::Requests, "p")).unwrap();
        writeln!(requests, "{}", initialize(1).to_line()).unwrap();
        let mut replies = BufReader::new(replies);
        let line = transport::read_line(&mut replies).unwrap().unwrap();
        assert!(Response::parse(&line).unwrap().outcome.is_ok());
    }
}
