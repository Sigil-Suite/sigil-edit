// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the bridge reaches the running app: a local socket or named pipe
//! that only the user's account can open (12.1). Nothing here uses the
//! network: there is no TCP or HTTP listener, and no remote access.
//!
//! - **macOS and Linux:** a Unix domain socket, `mcp.sock`, in a folder
//!   only the user can open (mode `0700`): `$XDG_RUNTIME_DIR/sigiledit` on
//!   Linux (or `~/.local/state/SigilEdit/agent` without it), and
//!   `~/Library/Application Support/SigilEdit/agent` on macOS. The socket
//!   itself is `0600`. The folder's mode is what keeps other accounts out.
//! - **Windows:** a named pipe with a random name,
//!   `\\.\pipe\sigiledit-mcp-<32 hex digits>`, which the app writes to a
//!   file only the user can read and the bridge reads it from
//!   ([`crate::pipe_name`]), so another account cannot take the name first
//!   and pose as SigilEdit. Its access list allows the user's own account
//!   only, and it refuses remote clients. The standard library cannot
//!   create a pipe, so the app supplies the listening side ([`Transport`]);
//!   the bridge opens it as a file.
//!
//! Each client opens the endpoint twice: one stream carries its requests,
//! the other SigilEdit's replies, each named by its first line, a
//! [`hello`]. A Windows pipe opened by the standard library cannot be read
//! on one thread while another writes it, so each stream is only ever read
//! or only ever written. [`memory`] is the same in one process, for tests.

use std::ffi::OsString;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::pipe_name::NameFile;

/// One stream of a connection, either end.
pub trait Duplex: Read + Write + Send {}

impl<T: Read + Write + Send> Duplex for T {}

/// A stream of a connection.
pub type Stream = Box<dyn Duplex>;

/// The listening end: gives each stream a client opens.
pub trait Listener: Send {
    /// Waits for the next stream a client opens.
    fn accept(&self) -> io::Result<Stream>;
}

/// A way for the bridge to reach the app, and for the app to listen.
pub trait Transport: Send + Sync {
    /// Starts listening. Refused when another copy of SigilEdit listens
    /// there already.
    fn listen(&self) -> io::Result<Box<dyn Listener>>;
    /// Opens one stream to the app listening there.
    fn connect(&self) -> io::Result<Stream>;
    /// Where it is, for messages.
    fn describe(&self) -> String;
}

/// The local socket (macOS, Linux) or named pipe (Windows) at one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    path: PathBuf,
}

impl Endpoint {
    /// The socket or pipe at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The user's endpoint on this machine; `None` when the environment
    /// names no folder for it. On Windows, the pipe named in the user's
    /// [`NameFile`], and `None` when there is no name there (SigilEdit is
    /// not listening): never a fixed name.
    pub fn for_user() -> Option<Self> {
        if cfg!(windows) {
            NameFile::for_user()?.read().map(Self::new)
        } else {
            endpoint_path(std::env::consts::OS, |name| std::env::var_os(name)).map(Self::new)
        }
    }

    /// The socket's or pipe's path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The file name of the socket.
pub const SOCKET_NAME: &str = "mcp.sock";

/// The socket's path on the operating system `os` (as in
/// [`std::env::consts::OS`]), read from the environment through `var`:
///
/// - Windows: `None`. Its pipe has no fixed name: the app names it at
///   random, and the bridge reads the name from [`NameFile`];
/// - macOS: `$HOME/Library/Application Support/SigilEdit/agent/mcp.sock`;
/// - elsewhere: `$XDG_RUNTIME_DIR/sigiledit/mcp.sock`, or else
///   `$HOME/.local/state/SigilEdit/agent/mcp.sock`.
///
/// `None` when the variables it needs are not set or are empty.
pub fn endpoint_path(os: &str, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| var(name).filter(|value| !value.is_empty());
    match os {
        "windows" => None,
        "macos" => var("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("SigilEdit")
                .join("agent")
                .join(SOCKET_NAME)
        }),
        _ => var("XDG_RUNTIME_DIR")
            .map(|dir| PathBuf::from(dir).join("sigiledit").join(SOCKET_NAME))
            .or_else(|| {
                var("HOME").map(|home| {
                    PathBuf::from(home)
                        .join(".local")
                        .join("state")
                        .join("SigilEdit")
                        .join("agent")
                        .join(SOCKET_NAME)
                })
            }),
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    /// The socket listening, removed when dropped.
    struct SocketListener {
        listener: UnixListener,
        path: PathBuf,
    }

    impl Listener for SocketListener {
        fn accept(&self) -> io::Result<Stream> {
            let (stream, _) = self.listener.accept()?;
            Ok(Box::new(stream))
        }
    }

    impl Drop for SocketListener {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    impl Transport for Endpoint {
        /// Makes the socket's folder only the user's (`0700`), removes a
        /// socket left by a copy of SigilEdit that is gone, and binds the
        /// socket, `0600`. Refused when the folder cannot be made the
        /// user's alone, or another copy listens.
        fn listen(&self) -> io::Result<Box<dyn Listener>> {
            let folder = self
                .path
                .parent()
                .ok_or_else(|| io::Error::other("the socket's path has no folder"))?;
            fs::create_dir_all(folder)?;
            // Fails unless the folder is the user's own.
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
            let meta = fs::symlink_metadata(folder)?;
            if !meta.is_dir() || meta.permissions().mode() & 0o777 != 0o700 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{} cannot be made private to this user", folder.display()),
                ));
            }
            if fs::symlink_metadata(&self.path).is_ok() {
                if UnixStream::connect(&self.path).is_ok() {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        crate::pipe_name::OTHER_WINDOW_MESSAGE,
                    ));
                }
                fs::remove_file(&self.path)?;
            }
            let listener = UnixListener::bind(&self.path)?;
            let bound = SocketListener {
                listener,
                path: self.path.clone(),
            };
            fs::set_permissions(&self.path, fs::Permissions::from_mode(0o600))?;
            Ok(Box::new(bound))
        }

        fn connect(&self) -> io::Result<Stream> {
            Ok(Box::new(UnixStream::connect(&self.path)?))
        }

        fn describe(&self) -> String {
            self.path.display().to_string()
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::fs::OpenOptions;
    use std::time::Duration;

    /// Windows: all of the pipe's instances are busy.
    const ERROR_PIPE_BUSY: i32 = 231;
    /// Windows: no instance of the pipe exists, for a moment between two
    /// clients, or because the app is not listening.
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    impl Transport for Endpoint {
        /// The standard library cannot create a named pipe: the app
        /// listens with its own transport over this endpoint.
        fn listen(&self) -> io::Result<Box<dyn Listener>> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the named pipe is created by SigilEdit itself",
            ))
        }

        /// Opens the pipe, trying again for up to a second while its
        /// instances are busy or between two instances.
        fn connect(&self) -> io::Result<Stream> {
            let mut tries = 0;
            loop {
                match OpenOptions::new().read(true).write(true).open(&self.path) {
                    Ok(file) => return Ok(Box::new(file)),
                    Err(error)
                        if tries < 50
                            && matches!(
                                error.raw_os_error(),
                                Some(ERROR_PIPE_BUSY | ERROR_FILE_NOT_FOUND)
                            ) =>
                    {
                        tries += 1;
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(error) => return Err(error),
                }
            }
        }

        fn describe(&self) -> String {
            self.path.display().to_string()
        }
    }
}

/// A system with neither a local socket nor a named pipe, such as the
/// browser's wasm32: nothing listens and nothing connects. The web build
/// has no agent access; this is here so that the bridge compiles, and is
/// linted, for every target the workspace is checked for.
#[cfg(not(any(unix, windows)))]
mod unsupported {
    use super::*;

    fn refused() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "this system has no local socket or named pipe for agent access",
        )
    }

    impl Transport for Endpoint {
        fn listen(&self) -> io::Result<Box<dyn Listener>> {
            Err(refused())
        }

        fn connect(&self) -> io::Result<Stream> {
            Err(refused())
        }

        fn describe(&self) -> String {
            self.path.display().to_string()
        }
    }
}

/// Which stream of a connection a stream is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Half {
    /// The client's requests, which SigilEdit reads.
    Requests,
    /// SigilEdit's replies, which the client reads.
    Replies,
}

/// The first line of a stream: which half it is, and the token that pairs
/// it with the other half. Without its line end.
pub fn hello(half: Half, pair: &str) -> String {
    let half = match half {
        Half::Requests => "requests",
        Half::Replies => "replies",
    };
    json!({ "sigiledit-mcp": half, "pair": pair }).to_string()
}

/// Reads a stream's first line; `None` when it is not a [`hello`].
pub fn read_hello(line: &str) -> Option<(Half, String)> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let half = match value.get("sigiledit-mcp")?.as_str()? {
        "requests" => Half::Requests,
        "replies" => Half::Replies,
        _ => return None,
    };
    let pair = value.get("pair")?.as_str()?;
    (!pair.is_empty() && pair.len() <= 64).then(|| (half, pair.to_owned()))
}

/// A token no other connection of this machine uses at the same time.
fn pair_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_nanos())
        .unwrap_or_default();
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Opens a connection to the app over `transport`: its requests stream and
/// its replies stream, each already named.
pub fn connect_pair(transport: &dyn Transport) -> io::Result<(Stream, Stream)> {
    let pair = pair_token();
    let mut requests = transport.connect()?;
    writeln!(requests, "{}", hello(Half::Requests, &pair))?;
    requests.flush()?;
    let mut replies = transport.connect()?;
    writeln!(replies, "{}", hello(Half::Replies, &pair))?;
    replies.flush()?;
    Ok((requests, replies))
}

/// Reads one line, without its line end; `None` at the end of the stream.
pub fn read_line(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    while line.ends_with(['\n', '\r']) {
        line.pop();
    }
    Ok(Some(line))
}

/// Connections inside one process, for tests: the same listening and
/// connecting as a socket, over channels.
pub mod memory {
    use super::*;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex};

    /// One end of an in-memory stream.
    pub struct MemoryStream {
        to: Sender<Vec<u8>>,
        from: Receiver<Vec<u8>>,
        buffer: Vec<u8>,
        at: usize,
    }

    impl MemoryStream {
        /// Two connected ends.
        pub fn pair() -> (Self, Self) {
            let (a_to, b_from) = mpsc::channel();
            let (b_to, a_from) = mpsc::channel();
            let end = |to, from| Self {
                to,
                from,
                buffer: Vec::new(),
                at: 0,
            };
            (end(a_to, a_from), end(b_to, b_from))
        }
    }

    impl Read for MemoryStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.at == self.buffer.len() {
                match self.from.recv() {
                    Ok(chunk) => {
                        self.buffer = chunk;
                        self.at = 0;
                    }
                    // The other end is gone: the end of the stream.
                    Err(_) => return Ok(0),
                }
            }
            let n = buf.len().min(self.buffer.len() - self.at);
            buf[..n].copy_from_slice(&self.buffer[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    impl Write for MemoryStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            self.to
                .send(buf.to_vec())
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Where an in-memory listener waits. Clones share it.
    #[derive(Clone, Default)]
    pub struct MemoryTransport {
        listening: Arc<Mutex<Option<Sender<Stream>>>>,
    }

    impl MemoryTransport {
        /// Nothing listening.
        pub fn new() -> Self {
            Self::default()
        }

        /// Whether a listener is open.
        pub fn is_listening(&self) -> bool {
            self.listening
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
        }
    }

    struct MemoryListener {
        streams: Mutex<Receiver<Stream>>,
        listening: Arc<Mutex<Option<Sender<Stream>>>>,
    }

    impl Listener for MemoryListener {
        fn accept(&self) -> io::Result<Stream> {
            self.streams
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .recv()
                .map_err(|_| io::Error::from(io::ErrorKind::NotConnected))
        }
    }

    impl Drop for MemoryListener {
        fn drop(&mut self) {
            *self.listening.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    impl Transport for MemoryTransport {
        fn listen(&self) -> io::Result<Box<dyn Listener>> {
            let mut listening = self.listening.lock().unwrap_or_else(|e| e.into_inner());
            if listening.is_some() {
                return Err(io::Error::from(io::ErrorKind::AddrInUse));
            }
            let (sender, streams) = mpsc::channel();
            *listening = Some(sender);
            Ok(Box::new(MemoryListener {
                streams: Mutex::new(streams),
                listening: self.listening.clone(),
            }))
        }

        fn connect(&self) -> io::Result<Stream> {
            let listening = self.listening.lock().unwrap_or_else(|e| e.into_inner());
            let refused = || io::Error::from(io::ErrorKind::ConnectionRefused);
            let sender = listening.as_ref().ok_or_else(refused)?;
            let (client, server) = MemoryStream::pair();
            sender.send(Box::new(server)).map_err(|_| refused())?;
            Ok(Box::new(client))
        }

        fn describe(&self) -> String {
            "an in-memory link".to_owned()
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::BufReader;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    // @req-12.1 @unit: each system's endpoint is in the user's own place.
    #[test]
    fn the_endpoint_is_the_users_own() {
        assert_eq!(
            endpoint_path(
                "linux",
                env(&[("XDG_RUNTIME_DIR", "/run/user/1000"), ("HOME", "/home/a")])
            ),
            Some(
                Path::new("/run/user/1000")
                    .join("sigiledit")
                    .join("mcp.sock")
            )
        );
        assert_eq!(
            endpoint_path(
                "linux",
                env(&[("XDG_RUNTIME_DIR", ""), ("HOME", "/home/a")])
            ),
            Some(
                Path::new("/home/a")
                    .join(".local")
                    .join("state")
                    .join("SigilEdit")
                    .join("agent")
                    .join("mcp.sock")
            )
        );
        assert_eq!(
            endpoint_path("macos", env(&[("HOME", "/Users/a")])),
            Some(
                Path::new("/Users/a")
                    .join("Library")
                    .join("Application Support")
                    .join("SigilEdit")
                    .join("agent")
                    .join("mcp.sock")
            )
        );
        // Windows has no fixed pipe name: the bridge reads the random one
        // the app wrote (`pipe_name`).
        assert_eq!(
            endpoint_path(
                "windows",
                env(&[
                    ("USERNAME", "Jo Smith"),
                    ("USERDOMAIN", "CLINIC"),
                    ("LOCALAPPDATA", r"C:\Users\jo\AppData\Local")
                ])
            ),
            None
        );
        assert_eq!(endpoint_path("linux", env(&[])), None);
    }

    #[test]
    fn hellos_name_their_half_and_pair() {
        let line = hello(Half::Requests, "7-1-0");
        assert_eq!(
            read_hello(&line),
            Some((Half::Requests, "7-1-0".to_owned()))
        );
        assert_eq!(
            read_hello(&hello(Half::Replies, "x")),
            Some((Half::Replies, "x".to_owned()))
        );
        assert_eq!(
            read_hello(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#),
            None
        );
        assert_eq!(read_hello(&hello(Half::Replies, "")), None);
        assert_eq!(read_hello(&hello(Half::Replies, &"x".repeat(65))), None);
        assert_ne!(pair_token(), pair_token());
    }

    #[test]
    fn the_memory_link_carries_lines_both_ways() {
        let transport = memory::MemoryTransport::new();
        assert!(transport.connect().is_err(), "nothing listens yet");
        let listener = transport.listen().unwrap();
        assert!(transport.listen().is_err(), "one listener at a time");
        let (mut requests, replies) = connect_pair(&transport).unwrap();
        let mut first = BufReader::new(listener.accept().unwrap());
        let mut second = listener.accept().unwrap();
        let hello_line = read_line(&mut first).unwrap().unwrap();
        assert_eq!(read_hello(&hello_line).unwrap().0, Half::Requests);
        writeln!(requests, "ping").unwrap();
        assert_eq!(read_line(&mut first).unwrap().as_deref(), Some("ping"));
        writeln!(second, "pong").unwrap();
        let mut replies = BufReader::new(replies);
        assert_eq!(read_line(&mut replies).unwrap().as_deref(), Some("pong"));
        drop(second);
        assert_eq!(read_line(&mut replies).unwrap(), None);
        drop(listener);
        assert!(!transport.is_listening());
    }

    /// Whether this machine lets the test make a Unix socket: some
    /// sandboxes refuse every socket, with `EPERM`.
    #[cfg(unix)]
    pub(crate) fn sockets_refused() -> bool {
        let refused = std::os::unix::net::UnixDatagram::unbound()
            .err()
            .is_some_and(|error| error.kind() == io::ErrorKind::PermissionDenied);
        if refused {
            eprintln!("skipped: this machine refuses to make a Unix socket");
        }
        refused
    }

    // @req-12.1 @unit: the socket is the user's alone: its folder 0700 and
    // the socket 0600, and it is removed once nothing listens.
    #[cfg(unix)]
    #[test]
    fn the_socket_is_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        if sockets_refused() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sigiledit-mcp-sock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let folder = root.join("agent");
        // A folder left open to others is made private.
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        let endpoint = Endpoint::new(folder.join(SOCKET_NAME));
        // A socket file left behind by a copy that is gone.
        drop(std::os::unix::net::UnixListener::bind(endpoint.path()).unwrap());
        let listener = endpoint.listen().unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(endpoint.path()), 0o600);
        // A second copy is refused, and leaves the first listening.
        assert_eq!(
            endpoint.listen().err().map(|e| e.kind()),
            Some(io::ErrorKind::AddrInUse)
        );
        // The second copy found the first by connecting: its stream, closed
        // with no hello, is the first accepted, and the server ignores it.
        let mut probe = String::new();
        listener
            .accept()
            .unwrap()
            .read_to_string(&mut probe)
            .unwrap();
        assert_eq!(probe, "");
        let (mut requests, _replies) = connect_pair(&endpoint).unwrap();
        let mut accepted = BufReader::new(listener.accept().unwrap());
        writeln!(requests, "line").unwrap();
        assert!(read_hello(&read_line(&mut accepted).unwrap().unwrap()).is_some());
        assert_eq!(read_line(&mut accepted).unwrap().as_deref(), Some("line"));
        drop(listener);
        assert!(!endpoint.path().exists(), "the socket is removed");
        assert!(endpoint.connect().is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
