// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The end-to-end test of requirement 12.9's rule that a headless run
//! never saves in place, driven as an agent drives it: with no SigilEdit
//! open, the `sigiledit-mcp` bridge starts the real `sigiledit` program
//! headless (`--headless-agent`), the agent opens a file inside the agent
//! folder and edits it, and asks to save in place. The request is refused,
//! the file on disk is unchanged byte for byte, and the run, once the agent
//! leaves, is in the job history with the refusal in its report.
//!
//! The program runs with a home of the test's own (`HOME`, the XDG
//! folders, `APPDATA`, `LOCALAPPDATA`), whose settings have agent access on,
//! the agent folder and the output folder set, and the test's client
//! allowed before. The bridge finds the program by its path, as
//! `SIGILEDIT_APP` names it, and reaches it over that home's socket (macOS,
//! Linux) or named pipe (Windows). Where a sandbox refuses Unix sockets
//! there is no way to reach the program, and the test says so and stops.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sigiledit::agent::headless::{FLAG, IN_PLACE_REFUSED};
use sigiledit::agent::local_transport;
use sigiledit::jobs::JobStore;
use sigiledit::recovery::data_dir;
use sigiledit::settings::{SettingsStore, UiSettings, config_dir};
use sigiledit_mcp::Transport;
use sigiledit_mcp::bridge::{self, Starter};
use sigiledit_mcp::protocol::{Request, Response};
use sigiledit_mcp::transport::{self, memory::MemoryStream};
use test_corpus::{DEFAULT_SEED, SessionSpec};

/// The client the user allowed before, with the app open.
const CLIENT: &str = "Test Agent";

/// A folder of its own for the test, removed when dropped. Short, and in
/// `/tmp` on macOS, so the socket's path in its home fits the 104 bytes a
/// socket's path may have there.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let base = if cfg!(target_os = "macos") {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let dir = base.join(format!("se-hl-{}", std::process::id()));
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

/// The environment of a home of the test's own in `home`.
fn home_env(home: &Path) -> HashMap<&'static str, OsString> {
    let mut env = HashMap::new();
    for (name, folder) in [
        ("HOME", ""),
        ("USERPROFILE", ""),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_RUNTIME_DIR", "run"),
        ("APPDATA", "roaming"),
        ("LOCALAPPDATA", "local"),
    ] {
        let path = home.join(folder);
        std::fs::create_dir_all(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        env.insert(name, path.into_os_string());
    }
    env
}

/// Starts the real `sigiledit` program headless in the test's home, as the
/// bridge starts it, and keeps it to wait for.
struct ChildStarter {
    env: HashMap<&'static str, OsString>,
    child: Mutex<Option<Child>>,
}

impl Starter for ChildStarter {
    fn start(&self) -> std::io::Result<()> {
        let child = Command::new(env!("CARGO_BIN_EXE_sigiledit"))
            .arg(FLAG)
            .envs(&self.env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?;
        *self.child.lock().unwrap() = Some(child);
        Ok(())
    }
}

impl ChildStarter {
    /// Waits for the program to end on its own; whether it did in time.
    fn wait(&self, limit: Duration) -> bool {
        let Some(mut child) = self.child.lock().unwrap().take() else {
            return false;
        };
        let started = Instant::now();
        while started.elapsed() < limit {
            if let Ok(Some(_)) = child.try_wait() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        false
    }
}

/// The bridge on a stdin and stdout the test holds, its replies read on a
/// thread.
struct Agent {
    stdin: Option<MemoryStream>,
    replies: mpsc::Receiver<Response>,
    next: i64,
}

impl Agent {
    fn start(pair: (transport::Stream, transport::Stream)) -> Self {
        let (stdin, input) = MemoryStream::pair();
        let (output, stdout) = MemoryStream::pair();
        std::thread::spawn(move || {
            let _ = bridge::run_connected(Some(pair), BufReader::new(input), output);
        });
        let (sender, replies) = mpsc::channel();
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            while let Ok(Some(line)) = transport::read_line(&mut stdout) {
                if let Some(response) = Response::parse(&line) {
                    let _ = sender.send(response);
                }
            }
        });
        Self {
            stdin: Some(stdin),
            replies,
            next: 1,
        }
    }

    fn ask(&mut self, method: &str, params: Value) -> Response {
        let id = self.next;
        self.next += 1;
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{}", Request::call(id, method, params).to_line()).unwrap();
        let reply = self
            .replies
            .recv_timeout(Duration::from_secs(60))
            .expect("a reply in time");
        assert_eq!(reply.id, Value::from(id));
        reply
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.ask(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
        .outcome
        .expect("the call is answered")
    }

    fn data(&mut self, name: &str, arguments: Value) -> Value {
        let result = self.call(name, arguments);
        assert_eq!(result["isError"], false, "{name}: {result}");
        result["structuredContent"]["data"].clone()
    }
}

// @req-12.9 @e2e
// Scenario: A headless run never saves in place
//   Given SigilEdit is not open, and an agent folder is set up
//   When an agent, through the bridge, edits a file and asks to save it in
//   place
//   Then SigilEdit runs headless, the request is refused, and the file is
//   unchanged
//   And the run is in the job history, its report naming the refusal
#[test]
#[ignore = "e2e"]
fn headless_never_saves_in_place() {
    if sockets_refused() {
        eprintln!("this machine refuses Unix sockets: the headless program cannot be reached");
        return;
    }
    let dir = TempDir::new();
    let agent_folder = dir.0.join("agent");
    std::fs::create_dir_all(agent_folder.join("out")).unwrap();
    test_corpus::write_files(
        test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
        &agent_folder.join("patient"),
    )
    .unwrap();
    let ct = agent_folder.join("patient").join("ct").join("ct-001.dcm");
    let on_disk = std::fs::read(&ct).unwrap();

    // The user's settings, as the app left them: agent access on, the
    // agent folder and the output folder set, the client allowed.
    let env = home_env(&dir.0.join("h"));
    let var = |name: &str| env.get(name).cloned();
    let os = std::env::consts::OS;
    let settings = config_dir(os, var)
        .unwrap()
        .join("SigilEdit")
        .join("settings.json");
    SettingsStore::new(settings)
        .save(&UiSettings {
            agent_access: true,
            agent_folders: vec![agent_folder.clone()],
            agent_output_folder: Some(agent_folder.join("out")),
            agent_clients: vec![CLIENT.to_owned()],
            ..UiSettings::default()
        })
        .unwrap();
    let link: Arc<dyn Transport> = if cfg!(windows) {
        local_transport(
            env["LOCALAPPDATA"]
                .clone()
                .into_string()
                .map(PathBuf::from)
                .unwrap()
                .join("SigilEdit")
                .join(sigiledit_mcp::pipe_name::NAME_FILE),
        )
    } else {
        local_transport(sigiledit_mcp::transport::endpoint_path(os, var).unwrap())
    };

    // Nothing listens: the bridge starts SigilEdit headless and reaches it.
    assert!(transport::connect_pair(&*link).is_err(), "nothing listens");
    let starter = ChildStarter {
        env: env.clone(),
        child: Mutex::new(None),
    };
    let pair = bridge::connect_or_start(
        &|| transport::connect_pair(&*link),
        Some(&starter),
        bridge::RETRIES * 4,
        bridge::RETRY_DELAY,
    )
    .expect("the bridge reaches SigilEdit headless");
    let mut agent = Agent::start(pair);
    let initialized = agent.ask("initialize", json!({ "clientInfo": { "name": CLIENT } }));
    assert!(initialized.outcome.is_ok(), "{initialized:?}");

    // A pending edit in the headless session.
    agent.data("open_files", json!({ "paths": [ct.to_string_lossy()] }));
    let series = agent.data("list_series", json!({ "patient": 0, "study": 0 }));
    let file_id = series["series"][0]["instances"][0]["file_id"].clone();
    let set = agent.data(
        "set_element",
        json!({ "file_id": file_id, "path": "(0008,0080)", "value": "HEADLESS HOSPITAL" }),
    );
    assert_eq!(set["written_to_disk"], false);

    // A save in place is refused; the file is unchanged.
    let refused = agent.call("request_save", json!({ "mode": "in_place" }));
    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(refused["content"][0]["text"], IN_PLACE_REFUSED);
    assert_eq!(std::fs::read(&ct).unwrap(), on_disk, "byte for byte");
    let out = std::fs::read_dir(agent_folder.join("out")).unwrap().count();
    assert_eq!(out, 0, "no copy either");

    // The agent leaves: the headless program ends, and its run is in the
    // job history, the refusal in its report.
    agent.stdin = None;
    assert!(
        starter.wait(Duration::from_secs(30)),
        "SigilEdit ends once its last connection closes"
    );
    assert_eq!(std::fs::read(&ct).unwrap(), on_disk);
    let jobs = JobStore::in_data_dir(&data_dir(os, var).unwrap().join("SigilEdit"));
    let listed = jobs.list();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].client, CLIENT);
    assert_eq!(listed[0].files, 0);
    let report = std::fs::read_to_string(jobs.report_path(&listed[0])).unwrap();
    assert!(report.contains(IN_PLACE_REFUSED), "{report}");
}
