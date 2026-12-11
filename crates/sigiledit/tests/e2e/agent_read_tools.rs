// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end tests of the agent's read tools (12.3) and the agent folders
//! (12.10), driven through the window at the minimum window, 1024 × 700:
//! agent access is turned on in Tools › Agent Access (MCP)…, an agent
//! connects through the bridge, and the user chooses *Allow* in the prompt.
//!
//! - `smoke_agent_reads_masked_tags`, the smoke test of *Identifying values
//!   are masked by default* (#611): the agent reads every instance's tags;
//!   Patient Name, Patient ID, Patient Birth Date and the other Annex E
//!   attributes come back masked, and the UIDs, gantry angle, MU and
//!   geometry in full.
//! - The one end-to-end test of a path outside the agent folders: the
//!   agent's `open_files` is refused there, and opens inside them.
//!
//! The bridge reaches the app over a socket (macOS, Linux) or named pipe
//! (Windows) of the test's own; where a sandbox refuses to make a Unix
//! socket, over an in-memory link, which carries the same lines. The
//! helpers that connect an agent are shared with `agent_review_save`.

use std::cell::Cell;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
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
use sigiledit::ui::AppWindow;
use sigiledit_mcp::Transport;
use sigiledit_mcp::bridge;
use sigiledit_mcp::protocol::{PATH_REFUSED, Request, Response};
use sigiledit_mcp::transport;
use sigiledit_mcp::transport::memory::{MemoryStream, MemoryTransport};
use sigiledit_model::mask;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, LogicalSize};
use test_corpus::{DEFAULT_SEED, GANTRY_ANGLES, PATIENT_ID, PATIENT_NAME, SessionSpec};

/// The synthetic patient's birth date, as the corpus writes it.
const BIRTH_DATE: &str = "19700101";

thread_local! {
    static BACKEND_READY: Cell<bool> = const { Cell::new(false) };
}

/// A folder of its own for one test, removed when dropped.
pub(super) struct TempDir(pub(super) PathBuf);

impl TempDir {
    pub(super) fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sigiledit-e2e-{test}-{}", std::process::id()));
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

/// The link the bridge and the app use: the test's own socket or pipe in
/// `dir`, or an in-memory link where Unix sockets are refused.
pub(super) fn link(dir: &Path) -> Arc<dyn Transport> {
    if sockets_refused() {
        eprintln!("this machine refuses Unix sockets: an in-memory link stands in");
        Arc::new(MemoryTransport::new())
    } else if cfg!(windows) {
        local_transport(dir.join("agent").join(sigiledit_mcp::pipe_name::NAME_FILE))
    } else {
        local_transport(dir.join("agent").join("mcp.sock"))
    }
}

pub(super) fn open() -> Session {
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

pub(super) fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

pub(super) fn click(window: &AppWindow, label: &str) {
    slint::platform::update_timers_and_animations();
    find(window, label).mock_single_click(PointerEventButton::Left);
}

/// The bridge on a stdin and stdout the test holds, its replies read on a
/// thread.
pub(super) struct Agent {
    stdin: MemoryStream,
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
            stdin,
            replies,
            next: 1,
        }
    }

    fn send(&mut self, method: &str, params: Value) -> i64 {
        let id = self.next;
        self.next += 1;
        writeln!(
            self.stdin,
            "{}",
            Request::call(id, method, params).to_line()
        )
        .unwrap();
        id
    }

    pub(super) fn reply(&self) -> Response {
        self.replies
            .recv_timeout(Duration::from_secs(30))
            .expect("a reply in time")
    }

    /// The next reply, while the window takes the server's events and the
    /// tools' requests, as the event loop does.
    pub(super) fn reply_taking_events(&self, window: &AppWindow) -> Response {
        for _ in 0..3000 {
            window.invoke_agent_arrived();
            if let Ok(reply) = self.replies.recv_timeout(Duration::from_millis(10)) {
                return reply;
            }
        }
        panic!("no reply in time");
    }

    /// Sends the tool call `name`: its id.
    pub(super) fn send_call(&mut self, name: &str, arguments: Value) -> i64 {
        self.send(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
    }

    /// The data of a successful call of `name`.
    fn data(&mut self, name: &str, arguments: Value) -> Value {
        let id = self.send_call(name, arguments);
        let reply = self.reply();
        assert_eq!(reply.id, Value::from(id));
        let result = reply.outcome.expect("the call is answered");
        assert_eq!(result["isError"], false, "{name}: {result}");
        result["structuredContent"]["data"].clone()
    }

    /// Every row of `file_id`'s tags, page by page.
    fn all_tags(&mut self, file_id: u64) -> Vec<Value> {
        let mut rows = Vec::new();
        let mut offset = Value::from(0);
        while !offset.is_null() {
            let page = self.data(
                "get_tags",
                json!({ "file_id": file_id, "offset": offset, "limit": 500 }),
            );
            rows.extend(page["rows"].as_array().unwrap().iter().cloned());
            offset = page["next_offset"].clone();
        }
        rows
    }
}

/// Takes the server's events, as the event loop does, until `done`.
pub(super) fn wait_for(window: &AppWindow, done: impl Fn(&AppWindow) -> bool) {
    for _ in 0..1000 {
        window.invoke_agent_arrived();
        if done(window) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the server's events did not arrive");
}

/// Turns agent access on in Tools › Agent Access (MCP)…, connects an agent
/// through the bridge, and chooses *Allow* in the prompt, as the user does.
pub(super) fn connect_and_allow(session: &Session, transport: Arc<dyn Transport>) -> Agent {
    let window = session.window();
    session.agent().set_transport(transport.clone());
    window.invoke_agent_access_requested();
    click(window, "Agent access");
    click(window, "Done");
    assert_eq!(window.get_agent_status(), "Agent: on");
    let mut agent = Agent::start(transport);
    agent.send(
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": "Test Agent" } }),
    );
    assert!(agent.reply().outcome.is_ok());
    wait_for(window, |window| window.get_agent_consent_open());
    click(window, "Allow");
    assert!(!window.get_agent_consent_open());
    agent
}

// @req-12.3 @smoke: Identifying values are masked by default. When an agent
// reads the tags of an instance, then Patient Name, Patient ID, Patient
// Birth Date and the other identifying attributes of PS3.15 Annex E are
// masked, and the gantry angle, MU, UIDs and geometry are returned in full.
#[test]
fn smoke_agent_reads_masked_tags() {
    let dir = TempDir::new("agent-smoke");
    // The synthetic patient with the corpus's plans, whose fraction groups
    // hold Beam Meterset.
    test_corpus::write_files(
        test_corpus::plans_session(DEFAULT_SEED),
        &dir.0.join("patient"),
    )
    .unwrap();
    let session = open();
    session.open_paths(vec![dir.0.join("patient")]);
    let mut agent = connect_and_allow(&session, link(&dir.0));

    let files: Vec<_> = session
        .workspace()
        .files()
        .iter()
        .map(|open| (open.id.0, sigiledit_model::rt::kind(&open.file)))
        .collect();
    let row = |rows: &[Value], tag: &str| -> Value {
        rows.iter()
            .find(|row| row["tag"] == tag)
            .unwrap_or_else(|| panic!("a row {tag}"))
            .clone()
    };

    // Every element of every open file: masked exactly where the masking
    // rule says (every Annex E attribute that is not a standard UID, and
    // everything below one), and no identifying value anywhere.
    let mut checked_annex_e = 0;
    let mut by_file = Vec::new();
    for (file_id, kind) in files {
        let rows = agent.all_tags(file_id);
        for row in rows.iter().filter(|row| row["kind"] == "element") {
            let tags = path_tags(row["path"].as_str().unwrap());
            let masked = row["value"]["masked"].as_bool().unwrap();
            assert_eq!(masked, mask::is_masked(&tags), "{row}");
            assert_eq!(row["value"]["source"], "file_content", "{row}");
            if masked {
                assert_eq!(row["value"]["value"], "[masked]", "{row}");
                checked_annex_e += 1;
            }
        }
        let text = Value::from(rows.clone()).to_string();
        for identifying in [PATIENT_NAME, PATIENT_ID, BIRTH_DATE] {
            assert!(!text.contains(identifying), "leaks {identifying}");
        }
        for identifying in ["(0010,0010)", "(0010,0020)", "(0010,0030)"] {
            let shown = row(&rows, identifying);
            assert_eq!(shown["value"]["value"], "[masked]", "{identifying}");
            assert_eq!(shown["value"]["masked"], true);
        }
        for uid in ["(0008,0018)", "(0020,000D)", "(0020,000E)"] {
            let shown = row(&rows, uid);
            assert_eq!(shown["value"]["masked"], false, "{uid}");
            let shown = shown["value"]["value"].as_str().unwrap().to_owned();
            assert!(!shown.is_empty() && shown.chars().all(|c| c.is_ascii_digit() || c == '.'));
        }
        by_file.push((file_id, kind, rows));
    }
    assert!(checked_annex_e > by_file.len() * 3, "{checked_annex_e}");

    // In full, as the file holds them: a plan's gantry angle and Beam
    // Meterset (MU).
    let workspace = session.workspace();
    let (plan, plan_rows) = by_file
        .iter()
        .filter(|(_, kind, _)| *kind == Some(sigiledit_model::RtKind::Plan))
        .find(|(_, _, rows)| {
            rows.iter().any(|row| row["tag"] == "(300A,0086)")
                && rows.iter().any(|row| row["tag"] == "(300A,011E)")
        })
        .map(|(id, _, rows)| (*id, rows))
        .expect("a plan with beam metersets and gantry angles");
    let gantry = row(plan_rows, "(300A,011E)");
    assert_eq!(gantry["value"]["masked"], false);
    assert_eq!(
        gantry["value"]["value"],
        stored(&workspace, plan, &[0x300A_00B0, 0x300A_0111, 0x300A_011E])
    );
    let meterset = row(plan_rows, "(300A,0086)");
    assert_eq!(meterset["value"]["masked"], false);
    assert_eq!(meterset["value"]["source"], "file_content");
    let mu = stored(&workspace, plan, &[0x300A_0070, 0x300C_0004, 0x300A_0086]);
    assert!(!mu.is_empty());
    assert_eq!(meterset["value"]["value"], mu);
    // The small session's plan carries the corpus's gantry angles.
    assert!(by_file.iter().any(|(_, _, rows)| {
        rows.iter()
            .any(|row| row["tag"] == "(300A,011E)" && row["value"]["value"] == GANTRY_ANGLES[0])
    }));

    // Geometry: the CT's Image Position (Patient), Image Orientation
    // (Patient) and Pixel Spacing.
    let (ct, _, ct_rows) = by_file
        .iter()
        .find(|(_, kind, _)| kind.is_none())
        .expect("a CT image");
    for (geometry, tag) in [
        ("(0020,0032)", 0x0020_0032),
        ("(0020,0037)", 0x0020_0037),
        ("(0028,0030)", 0x0028_0030),
    ] {
        let shown = row(ct_rows, geometry);
        assert_eq!(shown["value"]["masked"], false, "{geometry}");
        assert_eq!(
            shown["value"]["value"],
            stored(&workspace, *ct, &[tag]),
            "{geometry}"
        );
    }
}

/// The value of the element at `tags` (each sequence's first item) of the
/// file `file_id`, as the file stores it, without its padding.
fn stored(workspace: &sigiledit_model::Workspace, file_id: u64, tags: &[u32]) -> String {
    let file = &workspace
        .get(sigiledit_model::FileId(file_id))
        .unwrap()
        .file;
    let (last, sequences) = tags.split_last().unwrap();
    let steps = sequences
        .iter()
        .map(|&sequence| sigiledit_dicom::PathStep { sequence, item: 0 })
        .collect();
    let path = sigiledit_dicom::ElementPath::nested(steps, *last);
    let element = sigiledit_model::tags::element_at(file, &path).expect("the element");
    match &element.value {
        sigiledit_dicom::Value::Bytes(bytes) => String::from_utf8_lossy(bytes)
            .trim_end_matches(['\0', ' '])
            .to_owned(),
        other => panic!("{other:?}"),
    }
}

/// The tags of the path `(gggg,eeee)[n]/(gggg,eeee)…`.
fn path_tags(path: &str) -> Vec<u32> {
    path.split('/')
        .map(|level| {
            let tag = &level[..11];
            let group = u32::from_str_radix(&tag[1..5], 16).unwrap();
            let element = u32::from_str_radix(&tag[6..10], 16).unwrap();
            (group << 16) | element
        })
        .collect()
}

// @req-12.10 @e2e: an agent's path outside the agent folders is refused.
// The user adds one agent folder; an agent's open_files outside it is
// refused and opens nothing; inside it, the files open, and the agent can
// read them.
#[test]
#[ignore = "e2e"]
fn open_files_outside_the_agent_folders_is_refused() {
    let dir = TempDir::new("agent-folders");
    let inside = dir.0.join("agent-in");
    let outside = dir.0.join("elsewhere");
    for folder in [&inside, &outside] {
        test_corpus::write_files(
            test_corpus::session(DEFAULT_SEED, &SessionSpec::SMALL),
            &folder.join("patient"),
        )
        .unwrap();
    }
    let session = open();
    session.agent().add_folder(inside.clone());
    let mut agent = connect_and_allow(&session, link(&dir.0));

    let id = agent.send_call(
        "open_files",
        json!({ "paths": [outside.join("patient").to_string_lossy()] }),
    );
    let refused = agent.reply();
    assert_eq!(refused.id, Value::from(id));
    assert_eq!(refused.outcome.expect_err("refused").code, PATH_REFUSED);
    // A path that leads out of the folder through `..` is refused too.
    let id = agent.send_call(
        "open_files",
        json!({ "paths": [inside.join("..").join("elsewhere").join("patient").to_string_lossy()] }),
    );
    let refused = agent.reply();
    assert_eq!(refused.id, Value::from(id));
    assert_eq!(refused.outcome.expect_err("refused").code, PATH_REFUSED);
    assert!(session.workspace().files().is_empty(), "nothing opened");

    let id = agent.send_call(
        "open_files",
        json!({ "paths": [inside.join("patient").to_string_lossy()] }),
    );
    // The UI thread adds what the tool read, as the event loop does.
    let mut opened = None;
    for _ in 0..3000 {
        session.window().invoke_agent_arrived();
        if let Ok(reply) = agent.replies.recv_timeout(Duration::from_millis(10)) {
            opened = Some(reply);
            break;
        }
    }
    let opened = opened.expect("open_files is answered");
    assert_eq!(opened.id, Value::from(id));
    let report = &opened.outcome.unwrap()["structuredContent"]["data"];
    let count = session.workspace().files().len();
    assert!(count > 0);
    assert_eq!(report["opened"], count);
    let patients = agent.data("list_patients", json!({}));
    assert_eq!(patients["patients"].as_array().unwrap().len(), 1);
}
