// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The SigilEdit MCP bridge: agent access to the workspace (12.1).
//!
//! This is a core crate. It is usable on its own, outside SigilEdit, and
//! other crates reach it only through its public API. It does not depend on
//! the UI (Slint) or on any other SigilEdit crate's internals.
//!
//! An agent reaches SigilEdit only over stdio, through the `sigiledit-mcp`
//! program ([`bridge`]). The bridge passes each line on to the running app
//! over a local socket (macOS and Linux) or named pipe (Windows) that only
//! the user's account can open ([`transport`]); when the app is not
//! running, it first starts the app's core headless, without a window
//! (12.9), and reaches that the same way. There is no TCP or HTTP
//! listener, and nothing here opens a network connection.
//!
//! In the app, [`server::Server`] accepts the bridge's connections and hands
//! every request to one [`handler`], which applies two gates before any
//! tool runs:
//!
//! 1. agent access is on and the user chose *Allow* in the consent prompt
//!    for this connection's client; and
//! 2. every path a tool is given is inside the agent folders
//!    ([`folders::AgentFolders::check`], 12.10).
//!
//! Only `initialize`, `ping` and `tools/list`, which carry no tag data, are
//! answered before *Allow*; a tool call sent before then waits, unanswered,
//! until the user chooses. The app adds its tools to the [`registry`];
//! every result that carries values from a file goes through the one
//! [`envelope`], which marks them as file content, masks identifying ones
//! and truncates long ones (12.3, 12.11).

pub mod bridge;
pub mod envelope;
pub mod folders;
pub mod handler;
pub mod pipe_name;
pub mod protocol;
pub mod registry;
pub mod server;
pub mod transport;

pub use envelope::{Envelope, UNTRUSTED_NOTE};
pub use folders::{AgentFolders, FolderError};
pub use handler::{Connection, Consent, SessionContext, SessionKind};
pub use registry::{Tool, ToolRegistry};
pub use server::{Server, ServerEvent};
pub use transport::{Endpoint, Transport};
