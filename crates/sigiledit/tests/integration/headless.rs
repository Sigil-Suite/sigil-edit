// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests of requirements 12.9, headless mode, and 12.10, agent
//! folders: the `@integration` scenarios *Headless runs write copies only,
//! into agent folders* and *Every headless run is audited* (#617), and
//! *Agents open files only inside agent folders* (#618), for a headless
//! run.
//!
//! Each runs SigilEdit's core headless in this process, as `sigiledit
//! --headless-agent` runs it: the app's session with its window built and
//! never shown, serving the `sigiledit-mcp` bridge over a socket (macOS,
//! Linux) or named pipe (Windows) of the test's own, or an in-memory link
//! where a sandbox refuses Unix sockets. The test takes the tools' requests
//! as the headless event loop would. The agent client was allowed before,
//! with the app open; one agent folder is set, holding the patient's files
//! and the output folder.

use std::cell::Cell;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde_json::{Value, json};
use sigiledit::Session;
use sigiledit::agent::headless::{FIRST_CONNECTION_WAIT, HeadlessHost, IN_PLACE_REFUSED};
use sigiledit::agent::local_transport;
use sigiledit::jobs::{JobStore, REPORT};
use sigiledit::links::NoLinks;
use sigiledit::recovery::RecoveryStore;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use sigiledit_mcp::Transport;
use sigiledit_mcp::bridge;
use sigiledit_mcp::protocol::{PATH_REFUSED, Request, Response};
use sigiledit_mcp::transport::{self, memory::MemoryStream, memory::MemoryTransport};
use slint::{ComponentHandle, LogicalSize, Model};
use test_corpus::{DEFAULT_SEED, SessionSpec};

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// The client the user allowed before.
const CLIENT: &str = "Test Agent";

/// The value the agent sets: Institution Name (0008,0080) of the first CT.
const NEW_INSTITUTION: &str = "HEADLESS HOSPITAL";

/// A folder of its own for one test, removed when dropped: `agent`, the
/// one agent folder, with the patient in `agent/patient` and the output
/// folder `agent/out`; `outside`, outside it; and `data`, the app's data
/// folder.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sigiledit-it-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("agent").join("out")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::fs::create_dir_all(dir.join("data")).unwrap();
        test_corpus::write_files(
            test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
            &dir.join("agent").join("patient"),
        )
        .unwrap();
        TempDir(dir)
    }

    fn path(&self, parts: &[&str]) -> PathBuf {
        parts
            .iter()
            .fold(self.0.clone(), |path, part| path.join(part))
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

/// The link the bridge and the headless core use: the test's own socket or
/// pipe in `dir`, or an in-memory link where Unix sockets are refused.
fn link(dir: &Path) -> Arc<dyn Transport> {
    if sockets_refused() {
        eprintln!("this machine refuses Unix sockets: an in-memory link stands in");
        Arc::new(MemoryTransport::new())
    } else if cfg!(windows) {
        local_transport(dir.join("link").join(sigiledit_mcp::pipe_name::NAME_FILE))
    } else {
        local_transport(dir.join("link").join("mcp.sock"))
    }
}

/// The app's session, its window built and never shown, on settings in
/// memory: `CLIENT` allowed before, the one agent folder and the output
/// folder inside it.
fn headless_session(dir: &TempDir, output: PathBuf) -> Session {
    if !BACKEND_READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let settings = SharedSettings::load(None);
    settings.update(|settings| {
        settings.agent_folders = vec![dir.path(&["agent"])];
        settings.agent_output_folder = Some(output);
        settings.agent_clients = vec![CLIENT.to_owned()];
    });
    sigiledit::build_session(
        settings,
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the session is built")
}

/// SigilEdit's core headless on the test's link, its runs recorded in
/// `dir`'s data folder.
fn start(dir: &TempDir) -> (HeadlessHost, Arc<dyn Transport>) {
    let session = headless_session(dir, dir.path(&["agent", "out"]));
    session.keep_change_logs(dir.path(&["data"]));
    let transport = link(&dir.0);
    let host = HeadlessHost::start(
        session,
        transport.clone(),
        Some(JobStore::in_data_dir(&dir.path(&["data"]))),
    );
    assert_eq!(host.not_listening(), None, "it listens");
    assert!(
        !host.session().window().window().is_visible(),
        "no window is shown"
    );
    (host, transport)
}

/// The bridge on a stdin and stdout the test holds, its replies read on a
/// thread.
struct Agent {
    stdin: Option<MemoryStream>,
    replies: mpsc::Receiver<Response>,
    next: i64,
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

    /// Sends `method` with `params`, and waits for its answer while the
    /// headless core takes the tools' requests, as its event loop does.
    fn ask(&mut self, host: &HeadlessHost, method: &str, params: Value) -> Response {
        let id = self.next;
        self.next += 1;
        let stdin = self.stdin.as_mut().expect("the bridge is open");
        writeln!(stdin, "{}", Request::call(id, method, params).to_line()).unwrap();
        for _ in 0..6000 {
            host.session().window().invoke_agent_arrived();
            if let Ok(reply) = self.replies.recv_timeout(Duration::from_millis(10)) {
                assert_eq!(reply.id, Value::from(id));
                return reply;
            }
        }
        panic!("no reply to {method} in time");
    }

    /// Calls the tool `name`: its result, error or not.
    fn call(&mut self, host: &HeadlessHost, name: &str, arguments: Value) -> Value {
        self.ask(
            host,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
        .outcome
        .expect("the call is answered")
    }

    /// The data of a call of `name` that succeeded.
    fn data(&mut self, host: &HeadlessHost, name: &str, arguments: Value) -> Value {
        let result = self.call(host, name, arguments);
        assert_eq!(result["isError"], false, "{name}: {result}");
        result["structuredContent"]["data"].clone()
    }

    /// Ends the agent: its input closes, and the bridge with it.
    fn close(&mut self) {
        self.stdin = None;
    }
}

/// An agent connected to the headless core, `CLIENT`, with the patient's
/// folder open.
fn connect(host: &HeadlessHost, transport: Arc<dyn Transport>, dir: &TempDir) -> Agent {
    let mut agent = Agent::start(transport);
    let initialized = agent.ask(
        host,
        "initialize",
        json!({ "clientInfo": { "name": CLIENT } }),
    );
    assert!(initialized.outcome.is_ok(), "{initialized:?}");
    let opened = agent.data(
        host,
        "open_files",
        json!({ "paths": [dir.path(&["agent", "patient"]).to_string_lossy()] }),
    );
    assert!(opened["opened"].as_u64().unwrap() > 0, "{opened}");
    agent
}

/// Every file under `folder`, with its bytes.
fn disk(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                files.push((path, bytes));
            }
        }
    }
    files.sort();
    files
}

/// The first CT's file_id.
fn first_ct(host: &HeadlessHost) -> u64 {
    host.session()
        .workspace()
        .files()
        .iter()
        .find(|open| open.location.file_name() == "ct-001.dcm")
        .expect("the CT is open")
        .id
        .0
}

/// The text of a tool's error.
fn error_text(result: &Value) -> String {
    assert_eq!(result["isError"], true, "{result}");
    result["content"][0]["text"].as_str().unwrap().to_owned()
}

/// Waits until the headless run is over, as its event loop does, and ends
/// it.
fn finish(host: HeadlessHost) -> Option<sigiledit::jobs::JobRecord> {
    for _ in 0..1000 {
        host.session().window().invoke_agent_arrived();
        if host.finished(FIRST_CONNECTION_WAIT) {
            return host.finish();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the run did not end once the agent left");
}

// @req-12.9 @integration
// Scenario: Headless runs write copies only, into agent folders
//   Given the app window is closed and one agent folder is configured
//   When an agent de-identifies a dataset through the bridge
//   Then the output is written as copies inside the agent folder
//   And a request to save in place is refused
//   And a request to write outside the agent folder is refused
#[test]
fn headless_runs_write_copies_only_into_agent_folders() {
    let dir = TempDir::new("headless-copies");
    let (host, transport) = start(&dir);
    let mut agent = connect(&host, transport, &dir);
    let originals = disk(&dir.path(&["agent", "patient"]));

    // When the agent de-identifies the patient: copies, in the output
    // folder inside the agent folder; the originals are as they were.
    let deid = agent.data(
        &host,
        "deidentify",
        json!({
            "patient": 0,
            "values": { "PatientID": "PT-HEADLESS", "PatientName": "HEADLESS^ONE" },
        }),
    );
    let copies = deid["copies_written"].as_u64().unwrap();
    assert!(copies > 0, "{deid}");
    let out = disk(&dir.path(&["agent", "out"]));
    let dicom = out
        .iter()
        .filter(|(path, _)| path.extension().is_some_and(|e| e == "dcm"))
        .count();
    assert_eq!(dicom as u64, copies);
    assert_eq!(disk(&dir.path(&["agent", "patient"])), originals);
    assert!(disk(&dir.path(&["outside"])).is_empty());

    // An edit stays pending in the headless session; a save in place, the
    // default, is refused, and nothing is written.
    let set = agent.data(
        &host,
        "set_element",
        json!({ "file_id": first_ct(&host), "path": "(0008,0080)", "value": NEW_INSTITUTION }),
    );
    assert_eq!(set["written_to_disk"], false);
    assert_eq!(host.session().workspace().pending().len(), 1);
    for arguments in [json!({}), json!({ "mode": "in_place" })] {
        let refused = agent.call(&host, "request_save", arguments);
        assert_eq!(error_text(&refused), IN_PLACE_REFUSED);
    }
    assert_eq!(disk(&dir.path(&["agent", "patient"])), originals);
    assert_eq!(
        host.session().workspace().pending().len(),
        1,
        "still pending"
    );

    // A write outside the agent folder is refused: copies into an output
    // folder outside it, and de-identified copies too.
    host.session()
        .agent()
        .set_output(Some(dir.path(&["outside"])));
    let outside = agent.call(&host, "request_save", json!({ "mode": "copies" }));
    assert!(
        error_text(&outside).contains("outside every agent folder"),
        "{outside}"
    );
    let outside = agent.call(&host, "deidentify", json!({ "patient": 0 }));
    assert!(
        error_text(&outside).contains("outside every agent folder"),
        "{outside}"
    );
    assert!(disk(&dir.path(&["outside"])).is_empty(), "nothing written");
    assert_eq!(host.session().workspace().pending().len(), 1);

    // Copies into the output folder inside it are written at once, with no
    // one to approve them, and the edit leaves pending changes.
    host.session()
        .agent()
        .set_output(Some(dir.path(&["agent", "out"])));
    let before = disk(&dir.path(&["agent", "out"])).len();
    let saved = agent.data(&host, "request_save", json!({ "mode": "copies" }));
    assert_eq!(saved["files_written"], 1, "{saved}");
    assert_eq!(host.session().workspace().pending().len(), 0);
    assert!(disk(&dir.path(&["agent", "out"])).len() > before);
    assert_eq!(disk(&dir.path(&["agent", "patient"])), originals);
    assert!(disk(&dir.path(&["outside"])).is_empty());

    agent.close();
    finish(host);
}

// @req-12.9 @integration
// Scenario: Every headless run is audited
//   When a headless run finishes
//   Then it leaves a report holding its dry run and change log
//   And the run appears in the app's job history the next time the app
//   opens
#[test]
fn every_headless_run_is_audited() {
    let dir = TempDir::new("headless-audit");
    let (host, transport) = start(&dir);
    let mut agent = connect(&host, transport, &dir);
    agent.data(
        &host,
        "set_element",
        json!({ "file_id": first_ct(&host), "path": "(0008,0080)", "value": NEW_INSTITUTION }),
    );
    let refused = agent.call(&host, "request_save", json!({}));
    assert_eq!(error_text(&refused), IN_PLACE_REFUSED);
    agent.data(&host, "request_save", json!({ "mode": "copies" }));
    agent.data(
        &host,
        "deidentify",
        json!({
            "patient": 0,
            "values": { "PatientID": "PT-AUDIT", "PatientName": "AUDIT^ONE" },
        }),
    );

    // When the run finishes: the agent leaves.
    agent.close();
    let record = finish(host).expect("the run is recorded");
    assert_eq!(record.client, CLIENT);
    assert_eq!(record.what, "Tag edits, Write copies, De-identify");
    assert_eq!(record.result.text(), "Completed");
    assert!(record.files > 1);

    // Then it leaves a report holding its dry run and its change log, each
    // edit marked as the agent's with its tool, and the refusal.
    let report =
        std::fs::read_to_string(JobStore::in_data_dir(&dir.path(&["data"])).report_path(&record))
            .unwrap();
    let dry_run = report.find("== Dry run ==").expect("a dry run");
    let log = report.find("== Change log ==").expect("a change log");
    assert!(dry_run < log, "{report}");
    assert!(report[dry_run..log].contains("Dry run 1:"), "{report}");
    assert!(report[dry_run..log].contains("ct-001.dcm"), "{report}");
    assert!(report[dry_run..log].contains("De-identify "), "{report}");
    let change_log = &report[log..];
    assert!(change_log.contains("Source"), "{report}");
    assert!(
        change_log.lines().any(|line| line.contains(NEW_INSTITUTION)
            && line.contains("Agent")
            && line.ends_with("set_element")),
        "{report}"
    );
    assert!(
        change_log.contains("De-identified copies written"),
        "{report}"
    );
    assert!(report.contains(IN_PLACE_REFUSED), "{report}");
    assert!(
        dir.path(&["data", "jobs", &record.id, REPORT]).is_file(),
        "beside its record in the data folder"
    );

    // And the run appears in the job history the next time the app opens.
    let app = headless_session(&dir, dir.path(&["agent", "out"]));
    app.window()
        .window()
        .set_size(LogicalSize::new(1024.0, 700.0));
    app.window().show().unwrap();
    app.enable_recovery(RecoveryStore::new(dir.path(&["data", "recovery.json"])));
    app.window().invoke_job_history_requested();
    assert!(app.window().get_job_history_open());
    let rows = app.window().get_job_rows();
    assert_eq!(rows.row_count(), 1);
    let row = rows.row_data(0).unwrap();
    assert_eq!(row.who, CLIENT);
    assert_eq!(row.what, "Tag edits, Write copies, De-identify");
    assert_eq!(row.result, "Completed");
    assert!(!row.failed);
    assert!(row.when.starts_with("Today ") || row.when.starts_with("Yesterday "));
}

// @req-12.10 @integration
// Scenario: Agents open files only inside agent folders
//   Given an agent is connected
//   When the agent asks to open a file outside every agent folder
//   Then the request is refused
#[test]
fn a_headless_agent_opens_files_only_inside_agent_folders() {
    let dir = TempDir::new("headless-folders");
    test_corpus::write_files(
        test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
        &dir.path(&["outside", "patient"]),
    )
    .unwrap();
    let (host, transport) = start(&dir);
    let mut agent = connect(&host, transport, &dir);
    let open = host.session().workspace().files().len();

    let refused = agent.ask(
        &host,
        "tools/call",
        json!({
            "name": "open_files",
            "arguments": { "paths": [dir.path(&["outside", "patient"]).to_string_lossy()] },
        }),
    );
    let error = refused.outcome.expect_err("refused");
    assert_eq!(error.code, PATH_REFUSED);
    assert!(
        error.message.contains("outside the agent folders"),
        "{error:?}"
    );
    assert_eq!(host.session().workspace().files().len(), open);

    agent.close();
    finish(host);
}
