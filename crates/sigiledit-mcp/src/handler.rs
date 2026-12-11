// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The one request handler every connection goes through, and its two
//! gates (12.1, 12.10).
//!
//! A [`Connection`] reads the client's lines in order with
//! [`Connection::receive`]:
//!
//! - `initialize` names the client. While agent access is off it is
//!   refused. A client the user allowed before is allowed at once;
//!   otherwise the connection waits for the user's choice, and the outcome
//!   asks the app to show the consent prompt. A headless session has no
//!   window to ask in, so there a client the user has not allowed before
//!   is refused ([`HEADLESS_UNKNOWN_MESSAGE`]).
//! - `ping` and `tools/list` are answered at any time: they carry no tag
//!   data.
//! - `tools/call` is held, unanswered, while the connection waits for the
//!   user's choice. Once the user chooses ([`Connection::decide`]), the
//!   calls held are answered: run, after *Allow*; refused, after *Deny*,
//!   and the app then closes the connection.
//!
//! Every tool call passes [`handle`]: gate 1, agent access is on and this
//! client is allowed; gate 2, every path argument lies inside the agent
//! folders. Only then does the tool run.
//!
//! The handler reads the session through [`SessionContext`]: the app's
//! window, or its core started headless, without a window (12.9). The
//! client sees the same tools either way; only consent differs.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::folders::AgentFolders;
use crate::protocol::{
    self, ACCESS_OFF, INVALID_PARAMS, METHOD_NOT_FOUND, NO_CONSENT, NOT_INITIALIZED, PATH_REFUSED,
    Request, Response,
};
use crate::registry::ToolRegistry;

/// The message for a request while agent access is off.
pub const ACCESS_OFF_MESSAGE: &str =
    "Agent access is turned off in SigilEdit. Turn it on in Tools › Agent Access (MCP)….";
/// The message for a tool call the user has not allowed.
pub const NO_CONSENT_MESSAGE: &str = "The user has not allowed this agent to connect to SigilEdit.";
/// The message for a tool call refused because the user chose *Deny*.
pub const DENIED_MESSAGE: &str =
    "The user chose Deny: SigilEdit refused this agent and closed the connection.";
/// The message for `initialize` from a client the user has not allowed,
/// in a headless session, which has no window to ask in (12.9).
pub const HEADLESS_UNKNOWN_MESSAGE: &str = "SigilEdit is running headless, without its window, \
     and the user has not allowed this agent yet. Open SigilEdit and connect once while it is \
     open, so the user can choose Allow; headless runs then accept this agent.";
/// The name of a client that gives none in `initialize`.
pub const UNNAMED_CLIENT: &str = "An unnamed agent";

/// How the session the agent reaches was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    /// The app, with its window.
    Windowed,
    /// The app's core without a window.
    Headless,
}

/// What the handler reads of the session. The app gives it; it may be read
/// from any thread.
pub trait SessionContext: Send + Sync {
    /// How the session was started.
    fn kind(&self) -> SessionKind;
    /// Whether agent access is on.
    fn access_on(&self) -> bool;
    /// Whether the user chose *Allow* for `client` before.
    fn knows_client(&self, client: &str) -> bool;
    /// The agent folders and output folder, as they are now.
    fn folders(&self) -> AgentFolders;
    /// The name of the client whose tool call is running, as it gave it in
    /// `initialize`: given to a tool by [`handle`]; `None` elsewhere.
    fn client(&self) -> Option<&str> {
        None
    }
    /// The server's id of the connection whose tool call is running: given
    /// to a tool by [`handle`] when the server gave the connection one
    /// ([`Connection::with_id`]); `None` elsewhere.
    fn connection(&self) -> Option<u64> {
        None
    }
}

/// The session as one tool call reads it: `session`, and the name of the
/// client that made the call and its connection.
struct CallContext<'a> {
    session: &'a dyn SessionContext,
    client: Option<&'a str>,
    connection: Option<u64>,
}

impl SessionContext for CallContext<'_> {
    fn kind(&self) -> SessionKind {
        self.session.kind()
    }
    fn access_on(&self) -> bool {
        self.session.access_on()
    }
    fn knows_client(&self, client: &str) -> bool {
        self.session.knows_client(client)
    }
    fn folders(&self) -> AgentFolders {
        self.session.folders()
    }
    fn client(&self) -> Option<&str> {
        self.client
    }
    fn connection(&self) -> Option<u64> {
        self.connection
    }
}

/// Where a connection's consent stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    /// The client has not sent `initialize` yet.
    NotAsked,
    /// The consent prompt is waiting for the user.
    Waiting,
    /// The user chose *Allow*, now or before.
    Allowed,
    /// The user chose *Deny*.
    Denied,
}

/// What reading one line gives.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// The responses to send, in order.
    pub replies: Vec<Response>,
    /// The client to ask the user about, when this line started waiting
    /// for consent.
    pub ask: Option<String>,
}

/// One client's connection: see the module documentation.
#[derive(Debug, Clone)]
pub struct Connection {
    id: Option<u64>,
    client: Option<String>,
    consent: Consent,
    held: Vec<Request>,
}

impl Default for Connection {
    fn default() -> Self {
        Self::new()
    }
}

impl Connection {
    /// A connection that has sent nothing yet.
    pub fn new() -> Self {
        Self {
            id: None,
            client: None,
            consent: Consent::NotAsked,
            held: Vec::new(),
        }
    }

    /// A connection that has sent nothing yet, which the server knows as
    /// `id`: its tools are told the id ([`SessionContext::connection`]).
    pub fn with_id(id: u64) -> Self {
        Self {
            id: Some(id),
            ..Self::new()
        }
    }

    /// The server's id of the connection, when it gave one.
    pub fn id(&self) -> Option<u64> {
        self.id
    }

    /// The client's name, once it has sent `initialize`.
    pub fn client(&self) -> Option<&str> {
        self.client.as_deref()
    }

    /// Where its consent stands.
    pub fn consent(&self) -> Consent {
        self.consent
    }

    /// How many tool calls wait for the user's choice.
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// Reads one line from the client.
    pub fn receive(
        &mut self,
        line: &str,
        context: &dyn SessionContext,
        tools: &ToolRegistry,
    ) -> Outcome {
        let mut outcome = Outcome::default();
        let request = match protocol::parse(line) {
            Ok(Some(request)) => request,
            Ok(None) => return outcome,
            Err(error) => {
                outcome.replies.push(error);
                return outcome;
            }
        };
        // Notifications, such as `notifications/initialized`, need no
        // answer and change nothing.
        let Some(id) = request.id.clone() else {
            return outcome;
        };
        let reply = match request.method.as_str() {
            "initialize" if !context.access_on() => {
                Some(Response::error(id, ACCESS_OFF, ACCESS_OFF_MESSAGE))
            }
            "initialize" => {
                if self.client.is_none() {
                    let client = protocol::client_name(&request.params)
                        .unwrap_or_else(|| UNNAMED_CLIENT.to_owned());
                    if context.knows_client(&client) {
                        self.consent = Consent::Allowed;
                    } else if context.kind() == SessionKind::Headless {
                        // No window to ask in: refused, and asked about
                        // again only when it initializes again.
                        return Outcome {
                            replies: vec![Response::error(
                                id,
                                NO_CONSENT,
                                HEADLESS_UNKNOWN_MESSAGE,
                            )],
                            ask: None,
                        };
                    } else {
                        self.consent = Consent::Waiting;
                        outcome.ask = Some(client.clone());
                    }
                    self.client = Some(client);
                }
                Some(Response::result(
                    id,
                    protocol::initialize_result(&request.params),
                ))
            }
            "ping" => Some(Response::result(id, json!({}))),
            "tools/list" => Some(Response::result(id, tools.list())),
            "tools/call" => match self.consent {
                Consent::NotAsked => Some(Response::error(
                    id,
                    NOT_INITIALIZED,
                    "Send initialize before calling a tool.",
                )),
                Consent::Waiting => {
                    self.held.push(request);
                    None
                }
                Consent::Allowed | Consent::Denied => Some(handle(&request, self, context, tools)),
            },
            other => Some(Response::error(
                id,
                METHOD_NOT_FOUND,
                format!("SigilEdit has no method {other:?}."),
            )),
        };
        outcome.replies.extend(reply);
        outcome
    }

    /// The user chose *Allow* (`allow`) or *Deny* for this connection: the
    /// answers to the tool calls held meanwhile, run or refused. Nothing
    /// when the connection was not waiting.
    pub fn decide(
        &mut self,
        allow: bool,
        context: &dyn SessionContext,
        tools: &ToolRegistry,
    ) -> Vec<Response> {
        if self.consent != Consent::Waiting {
            return Vec::new();
        }
        self.consent = if allow {
            Consent::Allowed
        } else {
            Consent::Denied
        };
        let held = std::mem::take(&mut self.held);
        held.iter()
            .map(|request| {
                if allow {
                    handle(request, self, context, tools)
                } else {
                    Response::error(
                        request.id.clone().unwrap_or(Value::Null),
                        NO_CONSENT,
                        DENIED_MESSAGE,
                    )
                }
            })
            .collect()
    }
}

/// Answers the tool call `request` on `connection`, through both gates:
/// agent access is on and the client is allowed (gate 1), and every path
/// argument lies inside the agent folders (gate 2). The tool runs only
/// when both pass, on its arguments with each path replaced by the path
/// resolved.
pub fn handle(
    request: &Request,
    connection: &Connection,
    context: &dyn SessionContext,
    tools: &ToolRegistry,
) -> Response {
    let id = request.id.clone().unwrap_or(Value::Null);
    // Gate 1.
    if !context.access_on() {
        return Response::error(id, ACCESS_OFF, ACCESS_OFF_MESSAGE);
    }
    match connection.consent {
        Consent::Allowed => {}
        Consent::Denied => return Response::error(id, NO_CONSENT, DENIED_MESSAGE),
        Consent::NotAsked | Consent::Waiting => {
            return Response::error(id, NO_CONSENT, NO_CONSENT_MESSAGE);
        }
    }
    let Some(name) = request.params.get("name").and_then(Value::as_str) else {
        return Response::error(id, INVALID_PARAMS, "tools/call needs the tool's name.");
    };
    let Some(tool) = tools.get(name) else {
        return Response::error(
            id,
            INVALID_PARAMS,
            format!("SigilEdit has no tool named {name:?}."),
        );
    };
    let mut arguments = match request.params.get("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(arguments)) => arguments.clone(),
        Some(_) => {
            return Response::error(id, INVALID_PARAMS, "A tool's arguments must be an object.");
        }
    };
    // Gate 2.
    if !tool.path_arguments.is_empty() {
        let folders = context.folders();
        for &argument in tool.path_arguments {
            let Some(value) = arguments.get_mut(argument) else {
                continue;
            };
            if let Err(message) = check_paths(value, &folders) {
                return Response::error(id, PATH_REFUSED, message);
            }
        }
    }
    let arguments = Value::Object(arguments);
    let call = CallContext {
        session: context,
        client: connection.client(),
        connection: connection.id(),
    };
    match (tool.run)(&arguments, &call) {
        Ok(result) => Response::result(id, result),
        Err(message) => Response::result(
            id,
            json!({ "content": [{ "type": "text", "text": message }], "isError": true }),
        ),
    }
}

/// Checks the path, or each path of the list, `value` holds against
/// `folders`, and replaces each by the path resolved.
fn check_paths(value: &mut Value, folders: &AgentFolders) -> Result<(), String> {
    match value {
        Value::String(path) => {
            let resolved = folders
                .check(Path::new(path.as_str()))
                .map_err(|error| error.to_string())?;
            *path = resolved.to_string_lossy().into_owned();
            Ok(())
        }
        Value::Array(paths) => paths
            .iter_mut()
            .try_for_each(|path| check_paths_one(path, folders)),
        _ => Err("A path argument must be text, or a list of text.".to_owned()),
    }
}

/// [`check_paths`] for one entry of a list, which must be text.
fn check_paths_one(value: &mut Value, folders: &AgentFolders) -> Result<(), String> {
    if value.is_string() {
        check_paths(value, folders)
    } else {
        Err("A path argument must be text, or a list of text.".to_owned())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::protocol::Request;
    use crate::registry::Tool;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A session context the test sets.
    #[derive(Default)]
    pub(crate) struct FakeContext {
        pub(crate) on: bool,
        pub(crate) clients: Vec<String>,
        pub(crate) folders: AgentFolders,
        pub(crate) headless: bool,
    }

    impl SessionContext for FakeContext {
        fn kind(&self) -> SessionKind {
            if self.headless {
                SessionKind::Headless
            } else {
                SessionKind::Windowed
            }
        }
        fn access_on(&self) -> bool {
            self.on
        }
        fn knows_client(&self, client: &str) -> bool {
            self.clients.iter().any(|known| known == client)
        }
        fn folders(&self) -> AgentFolders {
            self.folders.clone()
        }
    }

    fn on() -> FakeContext {
        FakeContext {
            on: true,
            ..FakeContext::default()
        }
    }

    fn initialize(id: i64, client: &str) -> String {
        Request::call(
            id,
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": client } }),
        )
        .to_line()
    }

    fn call(id: i64, tool: &str, arguments: Value) -> String {
        Request::call(
            id,
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
        .to_line()
    }

    fn code(response: &Response) -> Option<i64> {
        response.outcome.as_ref().err().map(|error| error.code)
    }

    /// The registry with `ping`, and a tool `count` that counts its runs
    /// and takes the path argument `path`.
    fn tools(runs: Arc<AtomicUsize>) -> ToolRegistry {
        let mut tools = ToolRegistry::with_builtins();
        tools.add(Tool {
            name: "count",
            description: "Counts.",
            input_schema: json!({ "type": "object" }),
            path_arguments: &["path"],
            run: Arc::new(move |arguments, _| {
                runs.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "path": arguments.get("path") }))
            }),
        });
        tools
    }

    // @req-12.7 @unit: a tool learns the name of the client that called
    // it, as the save prompt names it; outside a call there is none.
    #[test]
    fn a_tool_is_told_its_client() {
        let mut tools = ToolRegistry::with_builtins();
        tools.add(Tool {
            name: "who",
            description: "Names the client.",
            input_schema: json!({ "type": "object" }),
            path_arguments: &[],
            run: Arc::new(|_, context| Ok(json!({ "client": context.client() }))),
        });
        let context = FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        };
        assert_eq!(context.client(), None);
        let mut connection = Connection::new();
        connection.receive(&initialize(1, "Test Agent"), &context, &tools);
        let outcome = connection.receive(&call(2, "who", json!({})), &context, &tools);
        let result = outcome.replies[0].outcome.clone().unwrap();
        assert_eq!(result["client"], "Test Agent");
    }

    // @req-12.1 @unit: with access off, initialize and every tool call are
    // refused, and no tool runs.
    #[test]
    fn with_access_off_nothing_runs() {
        let runs = Arc::new(AtomicUsize::new(0));
        let tools = tools(runs.clone());
        let context = FakeContext {
            on: false,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        };
        let mut connection = Connection::new();
        let outcome = connection.receive(&initialize(1, "Test Agent"), &context, &tools);
        assert_eq!(code(&outcome.replies[0]), Some(ACCESS_OFF));
        assert_eq!(outcome.ask, None);
        let outcome = connection.receive(&call(2, "ping", json!({})), &context, &tools);
        assert_eq!(code(&outcome.replies[0]), Some(NOT_INITIALIZED));
        // An allowed connection whose access is then turned off.
        let mut allowed = Connection::new();
        let known = FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        };
        allowed.receive(&initialize(1, "Test Agent"), &known, &tools);
        assert_eq!(allowed.consent(), Consent::Allowed);
        let outcome = allowed.receive(&call(2, "count", json!({})), &context, &tools);
        assert_eq!(code(&outcome.replies[0]), Some(ACCESS_OFF));
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    // @req-12.1 @unit: a client not allowed before waits for the user; its
    // tool calls, ping included, get no answer until the user chooses.
    // Allow runs them, in order.
    #[test]
    fn tool_calls_wait_for_allow() {
        let runs = Arc::new(AtomicUsize::new(0));
        let tools = tools(runs.clone());
        let context = on();
        let mut connection = Connection::new();
        let outcome = connection.receive(&initialize(1, "Test Agent"), &context, &tools);
        assert!(outcome.replies[0].outcome.is_ok());
        assert_eq!(outcome.ask.as_deref(), Some("Test Agent"));
        assert_eq!(connection.consent(), Consent::Waiting);
        assert_eq!(connection.client(), Some("Test Agent"));
        // No data meanwhile, but the list of tools and pings are answered.
        let listed = connection.receive(
            &Request::call(2, "tools/list", Value::Null).to_line(),
            &context,
            &tools,
        );
        assert!(listed.replies[0].outcome.is_ok());
        assert!(
            connection
                .receive(
                    &Request::call(3, "ping", Value::Null).to_line(),
                    &context,
                    &tools
                )
                .replies[0]
                .outcome
                .is_ok()
        );
        for id in [4, 5] {
            let held = connection.receive(&call(id, "ping", json!({})), &context, &tools);
            assert_eq!(held, Outcome::default(), "a call gets no answer");
        }
        assert_eq!(connection.held(), 2);
        // A second initialize does not ask again.
        let again = connection.receive(&initialize(6, "Other"), &context, &tools);
        assert_eq!(again.ask, None);
        assert_eq!(connection.client(), Some("Test Agent"));

        let replies = connection.decide(true, &context, &tools);
        assert_eq!(connection.consent(), Consent::Allowed);
        assert_eq!(
            replies
                .iter()
                .map(|reply| reply.id.clone())
                .collect::<Vec<_>>(),
            [Value::from(4), Value::from(5)]
        );
        assert!(replies.iter().all(|reply| reply.outcome.is_ok()));
        assert_eq!(connection.held(), 0);
        let now = connection.receive(&call(7, "count", json!({})), &context, &tools);
        assert!(now.replies[0].outcome.is_ok());
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // Deciding again changes nothing.
        assert!(connection.decide(false, &context, &tools).is_empty());
        assert_eq!(connection.consent(), Consent::Allowed);
    }

    // @req-12.1 @unit: Deny refuses the calls held, and every later one.
    #[test]
    fn deny_refuses_the_calls_held() {
        let runs = Arc::new(AtomicUsize::new(0));
        let tools = tools(runs.clone());
        let context = on();
        let mut connection = Connection::new();
        connection.receive(&initialize(1, "Test Agent"), &context, &tools);
        connection.receive(&call(2, "count", json!({})), &context, &tools);
        let replies = connection.decide(false, &context, &tools);
        assert_eq!(connection.consent(), Consent::Denied);
        assert_eq!(replies.len(), 1);
        assert_eq!(code(&replies[0]), Some(NO_CONSENT));
        assert_eq!(replies[0].id, Value::from(2));
        let later = connection.receive(&call(3, "ping", json!({})), &context, &tools);
        assert_eq!(code(&later.replies[0]), Some(NO_CONSENT));
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    // @req-12.1 @unit: a client allowed before is allowed at once, without
    // asking; its calls run.
    #[test]
    fn a_client_allowed_before_is_not_asked_again() {
        let tools = ToolRegistry::with_builtins();
        let context = FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        };
        let mut connection = Connection::new();
        let outcome = connection.receive(&initialize(1, "Test Agent"), &context, &tools);
        assert_eq!(outcome.ask, None);
        assert_eq!(connection.consent(), Consent::Allowed);
        let pong = connection.receive(&call(2, "ping", json!({})), &context, &tools);
        assert_eq!(pong.replies[0].outcome, Ok(protocol::text_result("pong")));
        // A client without a name is asked about as an unnamed agent.
        let mut unnamed = Connection::new();
        let outcome = unnamed.receive(
            &Request::call(1, "initialize", json!({})).to_line(),
            &context,
            &tools,
        );
        assert_eq!(outcome.ask.as_deref(), Some(UNNAMED_CLIENT));
    }

    // @req-12.7 @unit: a tool is told the id the server gave its
    // connection, and the client's name; a connection without an id gives
    // none.
    #[test]
    fn a_tool_is_told_its_connection() {
        let mut tools = ToolRegistry::with_builtins();
        tools.add(Tool {
            name: "whoami",
            description: "",
            input_schema: json!({}),
            path_arguments: &[],
            run: Arc::new(|_: &Value, context: &dyn SessionContext| {
                Ok(json!({ "connection": context.connection(), "client": context.client() }))
            }),
        });
        let context = FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            ..FakeContext::default()
        };
        let mut connection = Connection::with_id(42);
        assert_eq!(connection.id(), Some(42));
        connection.receive(&initialize(1, "Test Agent"), &context, &tools);
        let reply = connection.receive(&call(2, "whoami", json!({})), &context, &tools);
        assert_eq!(
            reply.replies[0].outcome,
            Ok(json!({ "connection": 42, "client": "Test Agent" }))
        );
        let mut plain = Connection::new();
        plain.receive(&initialize(1, "Test Agent"), &context, &tools);
        let reply = plain.receive(&call(2, "whoami", json!({})), &context, &tools);
        assert_eq!(
            reply.replies[0].outcome,
            Ok(json!({ "connection": null, "client": "Test Agent" }))
        );
        assert_eq!(context.connection(), None);
    }

    // @req-12.9 @unit: headless, there is no window to ask in. A client
    // the user allowed before is allowed at once; any other is refused at
    // initialize, asked about nowhere, and its tool calls are refused.
    #[test]
    fn headless_refuses_a_client_not_allowed_before() {
        let runs = Arc::new(AtomicUsize::new(0));
        let tools = tools(runs.clone());
        let context = FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            headless: true,
            ..FakeContext::default()
        };
        let mut known = Connection::new();
        let outcome = known.receive(&initialize(1, "Test Agent"), &context, &tools);
        assert!(outcome.replies[0].outcome.is_ok());
        assert_eq!(known.consent(), Consent::Allowed);
        let ran = known.receive(&call(2, "count", json!({})), &context, &tools);
        assert!(ran.replies[0].outcome.is_ok());

        let mut unknown = Connection::new();
        let outcome = unknown.receive(&initialize(1, "Other Agent"), &context, &tools);
        assert_eq!(outcome.ask, None, "no prompt to show");
        let error = outcome.replies[0].outcome.as_ref().unwrap_err();
        assert_eq!(error.code, NO_CONSENT);
        assert_eq!(error.message, HEADLESS_UNKNOWN_MESSAGE);
        assert_eq!(unknown.consent(), Consent::NotAsked);
        let refused = unknown.receive(&call(2, "count", json!({})), &context, &tools);
        assert_eq!(code(&refused.replies[0]), Some(NOT_INITIALIZED));
        assert_eq!(
            runs.load(Ordering::SeqCst),
            1,
            "only the known client's call ran"
        );
    }

    // @req-12.1 @unit: what is not a tool call is answered or refused
    // without running anything.
    #[test]
    fn other_messages_are_answered_without_running_a_tool() {
        let tools = ToolRegistry::with_builtins();
        let context = on();
        let mut connection = Connection::new();
        assert_eq!(
            connection.receive(
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                &context,
                &tools
            ),
            Outcome::default()
        );
        let bad = connection.receive("{ nope", &context, &tools);
        assert_eq!(code(&bad.replies[0]), Some(protocol::PARSE_ERROR));
        let unknown = connection.receive(
            &Request::call(1, "resources/list", Value::Null).to_line(),
            &context,
            &tools,
        );
        assert_eq!(code(&unknown.replies[0]), Some(METHOD_NOT_FOUND));
        let early = connection.receive(&call(2, "ping", json!({})), &context, &tools);
        assert_eq!(code(&early.replies[0]), Some(NOT_INITIALIZED));
    }

    // @req-12.10 @unit: gate 2. A path argument outside the agent folders
    // is refused before the tool runs; one inside is passed on resolved.
    #[test]
    fn path_arguments_pass_the_agent_folder_check() {
        let dir = std::env::temp_dir().join(format!("sigiledit-mcp-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::create_dir_all(dir.join("out")).unwrap();
        let runs = Arc::new(AtomicUsize::new(0));
        let tools = tools(runs.clone());
        let context = FakeContext {
            on: true,
            clients: vec!["Test Agent".to_owned()],
            folders: AgentFolders::from_parts([dir.join("in")], None),
            ..FakeContext::default()
        };
        let mut connection = Connection::new();
        connection.receive(&initialize(1, "Test Agent"), &context, &tools);
        let path = |p: PathBuf| Value::from(p.to_string_lossy().into_owned());

        let refused = connection.receive(
            &call(
                2,
                "count",
                json!({ "path": path(dir.join("out").join("a.dcm")) }),
            ),
            &context,
            &tools,
        );
        assert_eq!(code(&refused.replies[0]), Some(PATH_REFUSED));
        let listed = connection.receive(
            &call(
                3,
                "count",
                json!({ "path": [path(dir.join("in").join("a.dcm")), path(dir.join("out"))] }),
            ),
            &context,
            &tools,
        );
        assert_eq!(code(&listed.replies[0]), Some(PATH_REFUSED));
        let wrong = connection.receive(&call(4, "count", json!({ "path": 7 })), &context, &tools);
        assert_eq!(code(&wrong.replies[0]), Some(PATH_REFUSED));
        assert_eq!(runs.load(Ordering::SeqCst), 0, "no refused call ran");

        let allowed = connection.receive(
            &call(
                5,
                "count",
                json!({ "path": path(dir.join("in").join("a.dcm")) }),
            ),
            &context,
            &tools,
        );
        let resolved = std::fs::canonicalize(dir.join("in")).unwrap().join("a.dcm");
        assert_eq!(
            allowed.replies[0].outcome,
            Ok(json!({ "path": resolved.to_string_lossy() }))
        );
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        let unknown = connection.receive(&call(6, "save", json!({})), &context, &tools);
        assert_eq!(code(&unknown.replies[0]), Some(INVALID_PARAMS));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
