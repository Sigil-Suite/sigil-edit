// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `sigiledit-mcp`: the bridge an agent starts to reach SigilEdit (12.1).
//!
//! It speaks MCP over its standard input and output, and passes every
//! message on to SigilEdit over the user's own local socket (macOS, Linux)
//! or named pipe (Windows). It opens no network connection. On Windows it
//! finds the pipe by the random name SigilEdit writes to
//! `%LOCALAPPDATA%\SigilEdit\mcp-pipe-name`, never by a fixed name.
//!
//! When SigilEdit is open, the bridge reaches its window. When it is not,
//! the bridge starts SigilEdit's core headless, without a window (12.9):
//! the `sigiledit` program beside this one, or the one the `SIGILEDIT_APP`
//! environment variable names, with `--headless-agent`. That core ends
//! when the bridge's connection closes.
//!
//! Agent access must be turned on in SigilEdit, in Tools › Agent Access
//! (MCP)…; until then, and while SigilEdit cannot be reached, every request
//! is refused. Configure it in an MCP client as a stdio server whose
//! command is this program, with no arguments.

use std::io;

use sigiledit_mcp::bridge::{self, AppStarter, Starter};
use sigiledit_mcp::{Endpoint, transport};

fn main() -> io::Result<()> {
    // Read again at every try: on Windows the pipe's name is written only
    // once SigilEdit listens.
    let connect = || match Endpoint::for_user() {
        Some(endpoint) => transport::connect_pair(&endpoint),
        None => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no folder for the socket or pipe name",
        )),
    };
    let starter = AppStarter::for_this_bridge();
    let pair = bridge::connect_or_start(
        &connect,
        starter.as_ref().map(|starter| starter as &dyn Starter),
        bridge::RETRIES,
        bridge::RETRY_DELAY,
    );
    if pair.is_none() {
        eprintln!(
            "sigiledit-mcp: SigilEdit cannot be reached: agent access is off, SigilEdit could \
             not be started headless ({} beside this program, or {}), or this environment names \
             no folder for its socket or pipe name (HOME, XDG_RUNTIME_DIR or LOCALAPPDATA).",
            bridge::app_file_name(),
            bridge::APP_ENV
        );
    }
    bridge::run_connected(pair, io::stdin().lock(), io::stdout())
}
