// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The end-to-end test of the web build (requirement 1.3, SE-45), in
//! headless Chrome.
//!
//! - `smoke_web_build_opens_edits_and_saves_a_file` is the `@smoke` test of
//!   1.3's "The web build edits local files without a server": the web
//!   build, served as static files, opens a folder, edits a tag and saves
//!   in place, and the file holds the new value; no request carried file
//!   content. It runs once in each theme, at 1024 × 700 and at 1440 × 900.
//!   At each, the canvas the browser shows fills the window, with the
//!   statement and then with the workspace, and is drawn on; at 1440 × 900
//!   it follows the window when it is resized, and below 1024 × 700 it
//!   keeps the minimum size and the page scrolls.
//! - `smoke_unsupported_browser_shows_the_warning_and_loads_nothing` is the
//!   smoke test of 1.4's "A browser without file access gets a warning, not
//!   the editor": Chrome, with the File System Access API's pickers taken
//!   away, stands in for Safari and Firefox, which the pipeline has not. It
//!   gets the unsupported-browser page, in each theme at 1024 × 700, and
//!   never requests the editor's JavaScript glue or WebAssembly.
//! - `smoke_browser_without_javascript_shows_the_warning` checks the same
//!   page's `<noscript>` copy: Chrome with JavaScript turned off shows the
//!   warning, with its links, and loads nothing of the editor.
//! - `smoke_web_build_without_webgpu_shows_the_message` is the smoke test
//!   of 1.18's "The web build without WebGPU still edits tags": Chrome, with
//!   `navigator.gpu` taken away, opens a file and View › Graphics, which
//!   shows the no-WebGPU panel with the page's words, alike in both themes;
//!   then a tag edit is saved as before, and Find in All Files finds the
//!   saved value.
//! - `smoke_webdriver_client_reads_one_response_on_a_connection_kept_open`
//!   checks the test's own WebDriver client against a stand-in driver, so
//!   it runs without a browser: it reads one response and returns, though
//!   the driver keeps the connection open.
//!
//! It needs the web build packaged with its test hook
//! (`ci/web/package.sh <dir> --test-hook`) in `SIGILEDIT_WEB_DIST`, and a
//! running ChromeDriver at `SIGILEDIT_CHROMEDRIVER` (such as
//! `http://localhost:9515`); the pipeline's Web job gives both. Without
//! `SIGILEDIT_WEB_DIST` it says so and passes, as on the desktop jobs,
//! which have no browser.
//!
//! The test serves the folder itself, from `127.0.0.1`, logging every
//! request. The test page's folder is a folder of the browser's origin
//! private file system, written by the test and handed to the app through
//! the hook in place of the folder picker; the saved file is read back
//! through the same API. WebDriver is spoken over plain HTTP, so the test
//! needs no client library.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sigiledit_dicom::{LoadMode, Value as DicomValue};
use test_corpus::{DEFAULT_SEED, SessionSpec, session};

/// (0008,0080) Institution Name.
const INSTITUTION_NAME: u32 = 0x0008_0080;
/// What the test sets it to.
const NEW_VALUE: &str = "SMOKE WEB";
/// The folder of the origin private file system the test page opens.
const FOLDER: &str = "smoke";
/// The minimum window (1.13).
const WIDTH: u64 = 1024;
const HEIGHT: u64 = 700;
/// The windows the edit is made in: the minimum, and a larger one.
const VIEWPORTS: [(u64, u64); 2] = [(WIDTH, HEIGHT), (1440, 900)];
/// What the larger window is resized to.
const RESIZED: (u64, u64) = (1280, 800);
/// A window smaller than the minimum.
const SMALL: (u64, u64) = (800, 600);
/// How long the app is given to do each thing.
const PATIENCE: Duration = Duration::from_secs(90);

/// One request the static server answered.
#[derive(Clone, Debug)]
struct Logged {
    method: String,
    path: String,
    body: usize,
}

/// Serves the files in `dir` from `127.0.0.1` on a thread of its own,
/// logging every request; returns its address and the log.
fn serve(dir: PathBuf) -> (String, Arc<Mutex<Vec<Logged>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let address = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let logged = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let dir = dir.clone();
            let log = logged.clone();
            std::thread::spawn(move || answer(stream, &dir, &log));
        }
    });
    (address, log)
}

/// Answers one request on `stream` with the file it names under `dir`.
fn answer(stream: TcpStream, dir: &Path, log: &Mutex<Vec<Logged>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || line.is_empty() {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or("/").to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    let path = target.split('?').next().unwrap_or("/").to_owned();
    log.lock().unwrap().push(Logged {
        method: method.clone(),
        path: path.clone(),
        body: length,
    });

    let relative = path.trim_start_matches('/');
    let relative = if relative.is_empty() {
        "index.html"
    } else {
        relative
    };
    let file = Path::new(relative);
    let safe = file
        .components()
        .all(|component| matches!(component, Component::Normal(_)));
    let found = (method == "GET" && safe)
        .then(|| std::fs::read(dir.join(file)).ok())
        .flatten();
    let mut stream = stream;
    let _ = match found {
        Some(bytes) => {
            let kind = match file.extension().and_then(|e| e.to_str()) {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript",
                Some("wasm") => "application/wasm",
                Some("png") => "image/png",
                Some("ico") => "image/x-icon",
                Some("webmanifest") => "application/manifest+json",
                _ => "application/octet-stream",
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .and_then(|()| stream.write_all(&bytes))
        }
        None => stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    };
}

/// A WebDriver session, over plain HTTP.
struct Browser {
    /// `host:port` of the driver.
    driver: String,
    session: String,
}

/// The longest the test waits on ChromeDriver for any one exchange:
/// connecting, sending a command, or its answer. Longer than any single
/// command needs (starting Chrome, or a script given `PATIENCE`), so that a
/// stuck call fails at once, naming the call, rather than holding the step
/// until the pipeline's timeout.
const DRIVER_TIMEOUT: Duration = Duration::from_secs(120);

/// Sends `method path` with the JSON `body` to the driver at `driver`
/// (`host:port`) and reads one response: its head up to the blank line,
/// then exactly `Content-Length` bytes, or the chunks of a chunked body.
/// It never reads to the end of the stream, as ChromeDriver may keep the
/// connection open after it answers. Every connect, write and read is
/// bounded by `DRIVER_TIMEOUT`. The response's body, or why there is none.
fn exchange(driver: &str, method: &str, path: &str, body: &str) -> Result<Vec<u8>, String> {
    let fail = |what: &str, e: std::io::Error| {
        format!("{method} {path} to ChromeDriver at {driver}: {what}: {e}")
    };
    let mut last = None;
    let mut stream = None;
    for address in driver
        .to_socket_addrs()
        .map_err(|e| fail("no address", e))?
    {
        match TcpStream::connect_timeout(&address, DRIVER_TIMEOUT) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(e) => last = Some(e),
        }
    }
    let stream = stream.ok_or_else(|| {
        fail(
            "connect",
            last.unwrap_or_else(|| std::io::Error::other("no address")),
        )
    })?;
    stream
        .set_read_timeout(Some(DRIVER_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(DRIVER_TIMEOUT)))
        .map_err(|e| fail("set a timeout", e))?;
    let timed = |what: &str, e: std::io::Error| {
        if matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ) {
            fail(
                &format!("{what}: no progress within {} s", DRIVER_TIMEOUT.as_secs()),
                e,
            )
        } else {
            fail(what, e)
        }
    };
    let mut writer = &stream;
    write!(
        writer,
        "{method} {path} HTTP/1.1\r\nHost: {driver}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .and_then(|()| writer.flush())
    .map_err(|e| timed("send the request", e))?;

    let mut reader = BufReader::new(&stream);
    let mut length = None;
    let mut chunked = false;
    let mut status = String::new();
    reader
        .read_line(&mut status)
        .map_err(|e| timed("read the status line", e))?;
    if status.is_empty() {
        return Err(format!(
            "{method} {path} to ChromeDriver at {driver}: the connection closed with no answer"
        ));
    }
    loop {
        let mut header = String::new();
        let read = reader
            .read_line(&mut header)
            .map_err(|e| timed("read the headers", e))?;
        if read == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                length = value.parse::<usize>().ok();
            } else if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }

    let mut payload = Vec::new();
    if chunked {
        loop {
            let mut size = String::new();
            reader
                .read_line(&mut size)
                .map_err(|e| timed("read a chunk's size", e))?;
            let size = size.split(';').next().unwrap_or_default().trim();
            let size = usize::from_str_radix(size, 16).map_err(|e| {
                format!("{method} {path} to ChromeDriver at {driver}: a chunk size {size:?}: {e}")
            })?;
            let mut chunk = vec![0; size + 2];
            reader
                .read_exact(&mut chunk)
                .map_err(|e| timed("read a chunk", e))?;
            if size == 0 {
                break;
            }
            payload.extend_from_slice(&chunk[..size]);
        }
    } else if let Some(length) = length {
        payload.resize(length, 0);
        reader
            .read_exact(&mut payload)
            .map_err(|e| timed("read the body", e))?;
    } else {
        // Neither a length nor chunks: the body ends when the driver
        // closes, which the read timeout still bounds.
        reader
            .read_to_end(&mut payload)
            .map_err(|e| timed("read the body", e))?;
    }
    Ok(payload)
}

/// `method path` to the driver at `driver` with `body`; the response's
/// `value`.
fn webdriver(driver: &str, method: &str, path: &str, body: Option<&Value>) -> Value {
    let body = body.map(Value::to_string).unwrap_or_default();
    let payload = exchange(driver, method, path, &body).unwrap_or_else(|e| panic!("{e}"));
    let parsed: Value = serde_json::from_slice(&payload)
        .unwrap_or_else(|e| panic!("{method} {path}: not JSON ({e})"));
    let value = parsed.get("value").cloned().unwrap_or(Value::Null);
    if let Some(error) = value.get("error") {
        panic!("{method} {path}: {error}: {}", value["message"]);
    }
    value
}

/// A stand-in for ChromeDriver that answers each request on `responses`
/// in turn, one connection each, and keeps every connection open after it
/// answers, as ChromeDriver may. Its `host:port`.
fn kept_open_driver(responses: Vec<&'static [u8]>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let mut open = Vec::new();
        for response in responses {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            let mut writer = &stream;
            writer.write_all(response).unwrap();
            open.push(stream);
        }
        // Held open until the test's process ends.
        std::thread::sleep(Duration::from_secs(3600));
        drop(open);
    });
    address
}

/// The test's WebDriver client reads one response and returns, whether its
/// body has a length or comes in chunks, though the driver keeps the
/// connection open: the hang of pipeline run 20261208.9, where the client
/// read to the end of a stream that never ended. Needs no browser.
#[test]
fn smoke_webdriver_client_reads_one_response_on_a_connection_kept_open() {
    let driver = kept_open_driver(vec![
        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 29\r\n\r\n\
          {\"value\":{\"sessionId\":\"abc\"}}",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
          b\r\n{\"value\":{\"\r\n\
          d;x=1\r\nready\":true}}\r\n\
          0\r\n\r\n",
    ]);
    let start = Instant::now();
    let session = webdriver(&driver, "POST", "/session", Some(&json!({})));
    assert_eq!(session["sessionId"], "abc");
    let status = webdriver(&driver, "GET", "/status", None);
    assert_eq!(status["ready"], true);
    assert!(start.elapsed() < Duration::from_secs(30));
}

impl Browser {
    /// Headless Chrome, its page 1024 × 700.
    fn start(driver: &str) -> Self {
        let driver = driver
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        let capabilities = json!({
            "capabilities": { "alwaysMatch": {
                "browserName": "chrome",
                "goog:chromeOptions": { "args": [
                    "--headless=new",
                    "--no-sandbox",
                    "--disable-dev-shm-usage",
                    format!("--window-size={WIDTH},{HEIGHT}"),
                    // WebGL, which the app draws with, from the CPU.
                    "--use-angle=swiftshader",
                    "--enable-unsafe-swiftshader",
                ] },
                "goog:loggingPrefs": { "browser": "ALL" },
            } }
        });
        let started = webdriver(&driver, "POST", "/session", Some(&capabilities));
        let session = started["sessionId"]
            .as_str()
            .expect("a session id")
            .to_owned();
        let browser = Browser { driver, session };
        browser.fit_page((WIDTH, HEIGHT));
        browser
    }

    /// Gives the page itself `width` × `height`: at the start, before any
    /// page loads, 1024 × 700. `--window-size` sets the outer window, which
    /// headless Chrome takes its own frame out of, and growing the window
    /// does not grow the page past Chrome's virtual screen (pipeline run
    /// 20261208.14: a window 1129 high, a page 557 high). So the viewport
    /// is set directly; it resizes the page that is open at once, as the
    /// user resizing the browser's window would, and the override holds for
    /// every page the session opens after.
    fn fit_page(&self, (width, height): (u64, u64)) {
        self.cdp(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": width,
                "height": height,
                "deviceScaleFactor": 1,
                "mobile": false,
            }),
        );
        let size = self.run("done([window.innerWidth, window.innerHeight]);", json!([]));
        assert_eq!(
            size,
            json!([width, height]),
            "the page's size once its viewport is set to {width} × {height}"
        );
    }

    /// Accepts the "Not for clinical use" statement, and waits until the
    /// workspace has opened. The app's exports answer once its WebAssembly
    /// has started.
    fn accept_statement(&self) {
        let start = Instant::now();
        while self.state().is_none() {
            self.run(
                "const app = await import(new URL('sigiledit.js', document.baseURI).href);\n\
                 try { app.testAcceptStatement(); } catch (e) {}\n\
                 done(null);",
                json!([]),
            );
            assert!(
                start.elapsed() < PATIENCE,
                "the workspace opens\n{}",
                self.console()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Waits until the editor's canvas (`#canvas`) shows at `width` ×
    /// `height` CSS pixels and the app has sized its drawing surface to
    /// match: the canvas's own `width` and `height`, which Slint sets in
    /// device pixels when its window is resized. A canvas the app has not
    /// yet sized keeps the browser's 300 × 150. What [`READ_CANVAS`] read.
    fn wait_canvas(&self, what: &str, (width, height): (u64, u64)) -> Value {
        let start = Instant::now();
        loop {
            let canvas = self.run(READ_CANVAS, json!([]));
            let ratio = canvas["ratio"].as_f64().unwrap_or(1.0);
            let pixels = |size: u64| (size as f64 * ratio).round();
            if canvas["width"].as_f64() == Some(width as f64)
                && canvas["height"].as_f64() == Some(height as f64)
                && canvas["pixelWidth"].as_f64() == Some(pixels(width))
                && canvas["pixelHeight"].as_f64() == Some(pixels(height))
            {
                return canvas;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{what}: the canvas shows at {width} × {height}: {canvas}\n{}",
                self.console()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Waits until the part of the editor's canvas `canvas` (as
    /// [`READ_CANVAS`] read it) that the window shows has been drawn on:
    /// a screenshot of it holds several colours, and is not all one.
    /// Slint draws with WebGL, whose canvas the page cannot reliably read
    /// back, so the screenshot is taken through the DevTools protocol and
    /// decoded by the page in a canvas of its own.
    fn wait_drawn(&self, what: &str, canvas: &Value) {
        let number = |name: &str| canvas[name].as_f64().expect(name);
        let clip = json!({
            "x": number("left").max(0.0),
            "y": number("top").max(0.0),
            "width": number("width").min(number("viewportWidth")),
            "height": number("height").min(number("viewportHeight")),
            "scale": 1,
        });
        let start = Instant::now();
        loop {
            let shot = self.cdp(
                "Page.captureScreenshot",
                json!({ "format": "png", "clip": clip }),
            );
            let data = shot["data"].as_str().expect("a screenshot");
            let colours = self.run(COUNT_COLOURS, json!([data]));
            let count = colours["colours"].as_u64().unwrap_or(0);
            let most = colours["most"].as_f64().unwrap_or(1.0);
            if count >= 4 && most < 0.98 {
                return;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{what}: the canvas is drawn on: {colours} in {clip}\n{}",
                self.console()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
        let path = format!("/session/{}{path}", self.session);
        webdriver(&self.driver, method, &path, body)
    }

    /// Sends the Chrome DevTools Protocol command `cmd` with `params`.
    fn cdp(&self, cmd: &str, params: Value) -> Value {
        self.call(
            "POST",
            "/goog/cdp/execute",
            Some(&json!({ "cmd": cmd, "params": params })),
        )
    }

    fn open(&self, url: &str) {
        self.call("POST", "/url", Some(&json!({ "url": url })));
    }

    /// Runs `script`, an async function body that ends by calling `done`
    /// with its result, with `args`.
    fn run(&self, script: &str, args: Value) -> Value {
        let script = format!(
            "const done = arguments[arguments.length - 1];\n\
             const args = Array.from(arguments).slice(0, -1);\n\
             (async () => {{ {script} }})().then(done, e => done({{ failed: String(e) }}));"
        );
        let value = self.call(
            "POST",
            "/execute/async",
            Some(&json!({ "script": script, "args": args })),
        );
        if let Some(failed) = value.get("failed") {
            panic!("the page's script failed: {failed}\n{}", self.console());
        }
        value
    }

    /// Calls the app's `name` export with `args`; its result.
    fn app(&self, name: &str, args: Value) -> Value {
        self.run(
            &format!(
                "const app = await import(new URL('sigiledit.js', document.baseURI).href);\n\
                 done(await app.{name}(...args) ?? null);"
            ),
            args,
        )
    }

    /// The app's `testState()`, once the app has started; `None` before.
    fn state(&self) -> Option<Value> {
        let text = self.run(
            "const app = await import(new URL('sigiledit.js', document.baseURI).href);\n\
             try { done(app.testState()); } catch (e) { done(null); }",
            json!([]),
        );
        text.as_str()
            .map(|text| serde_json::from_str(text).unwrap())
    }

    /// Waits until `ready` holds of the app's state, and returns it.
    fn wait(&self, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            if let Some(state) = self.state()
                && ready(&state)
            {
                return state;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{what}: {:?}\n{}",
                self.state(),
                self.console()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The browser's console, for a failure's message.
    fn console(&self) -> String {
        let path = format!("/session/{}/se/log", self.session);
        let body = json!({ "type": "browser" }).to_string();
        match exchange(&self.driver, "POST", &path, &body) {
            Ok(response) => format!("browser console: {}", String::from_utf8_lossy(&response)),
            Err(e) => format!("browser console: none ({e})"),
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let path = format!("/session/{}", self.session);
        if let Err(e) = exchange(&self.driver, "DELETE", &path, "") {
            eprintln!("ending the WebDriver session: {e}");
        }
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(BASE64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn unbase64(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let digits: Vec<u32> = text
        .bytes()
        .filter(|&b| b != b'=')
        .map(|b| BASE64.iter().position(|&c| c == b).expect("base64") as u32)
        .collect();
    for chunk in digits.chunks(4) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &d)| n | (d << (18 - 6 * i)));
        for i in 0..chunk.len() - 1 {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    out
}

/// The text of `tag` in the Part 10 file `bytes`.
fn text(bytes: &[u8], tag: u32) -> String {
    let file = sigiledit_dicom::parse_bytes(bytes, LoadMode::Full).expect("a whole Part 10 file");
    match &file.body.get(tag).expect("the tag").value {
        DicomValue::Bytes(bytes) => String::from_utf8_lossy(bytes)
            .trim_end_matches(['\0', ' '])
            .to_owned(),
        _ => panic!("a value"),
    }
}

/// Writes the file `name` with `bytes` into a new folder [`FOLDER`] of the
/// origin private file system, and gives the folder to the app's test
/// hook in place of the folder picker.
const SET_UP_FOLDER: &str = "
    const [name, data] = args;
    const root = await navigator.storage.getDirectory();
    for await (const entry of root.keys()) {
        await root.removeEntry(entry, { recursive: true });
    }
    const dir = await root.getDirectoryHandle('smoke', { create: true });
    const file = await dir.getFileHandle(name, { create: true });
    const out = await file.createWritable();
    await out.write(Uint8Array.from(atob(data), c => c.charCodeAt(0)));
    await out.close();
    window.__sigiledit_test_dir = dir;
    done(true);
";

/// Every file under the origin private file system's root, by its path
/// with `/` separators, as base64.
const READ_BACK: &str = "
    const files = {};
    const walk = async (dir, path) => {
        for await (const [name, handle] of dir.entries()) {
            if (handle.kind === 'directory') {
                await walk(handle, path + name + '/');
            } else {
                const bytes = new Uint8Array(await (await handle.getFile()).arrayBuffer());
                let text = '';
                for (const b of bytes) { text += String.fromCharCode(b); }
                files[path + name] = btoa(text);
            }
        }
    };
    await walk(await navigator.storage.getDirectory(), '');
    done(files);
";

/// The editor's canvas as the browser shows it: its box in CSS pixels, its
/// drawing surface in device pixels, the statement's canvas once the
/// workspace has taken a new one, and the page's size and scroll size.
const READ_CANVAS: &str = "
    const canvas = document.getElementById('canvas');
    const statement = document.getElementById('statement-canvas');
    const rect = canvas.getBoundingClientRect();
    done({
        shown: getComputedStyle(canvas).display,
        left: rect.left,
        top: rect.top,
        width: rect.width,
        height: rect.height,
        pixelWidth: canvas.width,
        pixelHeight: canvas.height,
        ratio: window.devicePixelRatio,
        statement: statement ? getComputedStyle(statement).display : null,
        viewportWidth: window.innerWidth,
        viewportHeight: window.innerHeight,
        scrollWidth: document.documentElement.scrollWidth,
        scrollHeight: document.documentElement.scrollHeight,
    });
";

/// Scrolls the page as far as it goes, reads where it went, and scrolls it
/// back. A script can scroll a page whose overflow is `hidden`, which the
/// user cannot, so the root's and the body's computed overflow come too.
const SCROLL_TO_END: &str = "
    window.scrollTo(10000, 10000);
    const x = window.scrollX;
    const y = window.scrollY;
    window.scrollTo(0, 0);
    const overflow = (element) => {
        const style = getComputedStyle(element);
        return { X: style.overflowX, Y: style.overflowY };
    };
    done({
        x,
        y,
        html: overflow(document.documentElement),
        body: overflow(document.body),
    });
";

/// Decodes the PNG given as base64 in a canvas of the page's own, not in
/// the document, and counts its colours: how many there are, and the share
/// of the pixels the commonest has.
const COUNT_COLOURS: &str = "
    const [data] = args;
    const image = new Image();
    image.src = 'data:image/png;base64,' + data;
    await image.decode();
    const scratch = document.createElement('canvas');
    scratch.width = image.naturalWidth;
    scratch.height = image.naturalHeight;
    const context = scratch.getContext('2d', { willReadFrequently: true });
    context.drawImage(image, 0, 0);
    const pixels = context.getImageData(0, 0, scratch.width, scratch.height).data;
    const counts = new Map();
    for (let i = 0; i < pixels.length; i += 4) {
        const colour = (pixels[i] << 16) | (pixels[i + 1] << 8) | pixels[i + 2];
        counts.set(colour, (counts.get(colour) || 0) + 1);
    }
    let most = 0;
    for (const count of counts.values()) {
        most = Math.max(most, count);
    }
    done({
        width: scratch.width,
        height: scratch.height,
        colours: counts.size,
        most: most / Math.max(1, pixels.length / 4),
    });
";

// @req-1.3 @e2e @smoke
// Scenario: The web build edits local files without a server
//   Given SigilEdit is served as static files and opened in Chrome or Edge
//   When the user opens a local folder, edits a tag and saves in place
//   Then the file on disk holds the new value
//   And the browser made no request that carried file content
#[test]
fn smoke_web_build_opens_edits_and_saves_a_file() {
    let Some(dist) = std::env::var_os("SIGILEDIT_WEB_DIST") else {
        eprintln!(
            "SIGILEDIT_WEB_DIST is not set: the web build's smoke test runs in the pipeline's \
             Web job, which packages the web build and starts ChromeDriver."
        );
        return;
    };
    let driver = std::env::var("SIGILEDIT_CHROMEDRIVER")
        .expect("SIGILEDIT_CHROMEDRIVER names the running ChromeDriver");
    let (address, log) = serve(PathBuf::from(dist));

    let ct = session(DEFAULT_SEED, &SessionSpec::SMALL)
        .into_iter()
        .find(|file| file.name.ends_with(".dcm") && file.name.contains("ct"))
        .expect("a CT in the session");
    let name = Path::new(&ct.name)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_ne!(text(&ct.bytes, INSTITUTION_NAME), NEW_VALUE);

    let browser = Browser::start(&driver);
    for (width, height) in VIEWPORTS {
        for dark in [false, true] {
            edit_and_save(&browser, &address, (width, height), dark, &name, &ct.bytes);
        }
    }

    // Below the minimum window, the app keeps its minimum size and the page
    // scrolls.
    browser.fit_page(SMALL);
    browser.open(&format!("{address}/index.html"));
    let canvas = browser.wait_canvas("the statement, in a small window", (WIDTH, HEIGHT));
    assert_eq!(canvas["statement"], json!(null), "{canvas}");
    browser.accept_statement();
    let canvas = browser.wait_canvas("the workspace, in a small window", (WIDTH, HEIGHT));
    assert_eq!(canvas["statement"], json!("none"), "{canvas}");
    assert!(
        canvas["scrollWidth"].as_u64().unwrap() >= WIDTH
            && canvas["scrollHeight"].as_u64().unwrap() >= HEIGHT,
        "the page scrolls to the whole canvas: {canvas}"
    );
    let state = browser.state().expect("the workspace");
    assert_eq!(
        (state["width"].as_f64(), state["height"].as_f64()),
        (Some(WIDTH as f64), Some(HEIGHT as f64)),
        "the app keeps its minimum size"
    );
    browser.wait_drawn("the workspace, in a small window", &canvas);
    let scrolled = browser.run(SCROLL_TO_END, json!([]));
    assert!(
        scrolled["x"].as_f64().unwrap() > 0.0 && scrolled["y"].as_f64().unwrap() > 0.0,
        "the page scrolls to the whole canvas: {scrolled}"
    );
    for element in ["html", "body"] {
        for axis in ["X", "Y"] {
            let overflow = &scrolled[element][axis];
            assert!(
                overflow != "hidden" && overflow != "clip",
                "the user can scroll the page: {element}'s overflow-{axis} is {overflow}"
            );
        }
    }

    let log = log.lock().unwrap();
    assert!(!log.is_empty());
    for request in log.iter() {
        let Logged { method, path, body } = request;
        assert_eq!(method, "GET", "{method} {path}");
        assert_eq!(*body, 0, "no request carries content: {method} {path}");
    }
}

/// Opens the app in a window `width` × `height` in the dark or light theme,
/// checks that the statement and then the workspace fill the window and
/// are drawn, opens the test's folder holding `bytes` as `name`, edits a
/// tag, saves, and checks the files written. In a window larger than the
/// minimum, it then checks that the workspace follows the window when it is
/// resized.
fn edit_and_save(
    browser: &Browser,
    address: &str,
    (width, height): (u64, u64),
    dark: bool,
    name: &str,
    bytes: &[u8],
) {
    browser.fit_page((width, height));
    browser.open(&format!("{address}/index.html"));
    let at = format!("{width} × {height}, dark {dark}");

    // The "Not for clinical use" statement fills the window and is drawn,
    // on the page's one canvas.
    let canvas = browser.wait_canvas(&format!("the statement, {at}"), (width, height));
    assert_eq!(canvas["statement"], json!(null), "{canvas}");
    browser.wait_drawn(&format!("the statement, {at}"), &canvas);

    // Then the workspace, which fills the window as well, on a canvas of
    // its own, with the statement's hidden.
    browser.accept_statement();
    let canvas = browser.wait_canvas(&format!("the workspace, {at}"), (width, height));
    assert_eq!(canvas["shown"], json!("block"), "{canvas}");
    assert_eq!(
        canvas["statement"],
        json!("none"),
        "the statement's canvas is hidden: {canvas}"
    );
    browser.wait_drawn(&format!("the workspace, {at}"), &canvas);
    let supported = browser.app("fileAccessSupported", json!([]));
    assert_eq!(supported, json!(true), "Chrome has the file-access feature");
    let warned = browser.run(
        "done(!document.getElementById('unsupported').hidden);",
        json!([]),
    );
    assert_eq!(warned, json!(false), "no unsupported-browser page");
    browser.app("testDarkTheme", json!([dark]));
    let state = browser.wait("the theme", |state| state["dark"] == json!(dark));
    let viewport = browser.run("done([window.innerWidth, window.innerHeight]);", json!([]));
    assert_eq!(viewport, json!([width, height]), "the window");
    assert_eq!(
        (state["width"].as_f64(), state["height"].as_f64()),
        (Some(width as f64), Some(height as f64)),
        "the app fills the window, {at}"
    );

    // File › Open Folder…, given the test's folder.
    browser.run(SET_UP_FOLDER, json!([name, base64(bytes)]));
    browser.app("testOpenFolder", json!([]));
    browser.wait("the folder opens", |state| state["files"] == json!(1));

    // One tag edit, then File › Save and its primary button.
    browser.app("testEdit", json!([INSTITUTION_NAME, NEW_VALUE]));
    browser.wait("the edit is pending", |state| state["pending"] == json!(1));
    browser.app("testSave", json!([]));
    let saved = browser.wait("the save ends", |state| {
        state["saveError"] != json!("")
            || (state["pending"] == json!(0) && state["saveOpen"] == json!(false))
    });
    assert_eq!(saved["saveError"], json!(""), "the save succeeds");

    // The file on disk holds the new value, and its backup the old.
    let files = browser.run(READ_BACK, json!([]));
    let files: BTreeMap<String, Vec<u8>> = files
        .as_object()
        .expect("the files")
        .iter()
        .map(|(path, data)| (path.clone(), unbase64(data.as_str().unwrap())))
        .collect();
    let saved = &files[&format!("{FOLDER}/{name}")];
    assert_eq!(text(saved, INSTITUTION_NAME), NEW_VALUE, "{at}");
    // Exactly one backed-up DICOM file, in the save's dated folder
    // (`.sigiledit-backups/<day>/`, the day as the browser's clock has
    // it), holding the original's bytes.
    let root = format!("{FOLDER}/.sigiledit-backups/");
    let backups: Vec<_> = files
        .iter()
        .filter(|(path, _)| path.starts_with(&root) && path.ends_with(".dcm"))
        .collect();
    assert_eq!(backups.len(), 1, "one backup: {:?}", files.keys());
    let (backup, original) = backups[0];
    assert_eq!(original, bytes, "the backup is the original");
    let day = backup[root.len()..]
        .strip_suffix(&format!("/{name}"))
        .unwrap_or_else(|| panic!("{backup} is the backup of {name}"));
    assert!(
        !day.is_empty() && !day.contains('/'),
        "{backup} is in a dated folder"
    );
    // Beside it, the change log exported as CSV and JSON (*Also export
    // it as CSV and JSON* is ticked by default), naming the new value.
    for log in ["changelog.csv", "changelog.json"] {
        let path = format!("{root}{day}/{log}");
        let data = files
            .get(&path)
            .unwrap_or_else(|| panic!("{path} is written: {:?}", files.keys()));
        assert!(
            String::from_utf8_lossy(data).contains(NEW_VALUE),
            "{path} logs the edit"
        );
    }
    // Nothing else is written: no temporary file, journal or recovery
    // file.
    assert_eq!(files.len(), 4, "{:?}", files.keys());

    // The workspace follows the window as it is made smaller and larger
    // again.
    if (width, height) != (WIDTH, HEIGHT) {
        for size in [RESIZED, (width, height)] {
            let (width, height) = size;
            let at = format!("resized to {width} × {height}, dark {dark}");
            browser.fit_page(size);
            let canvas = browser.wait_canvas(&format!("the workspace, {at}"), size);
            browser.wait(&format!("the app follows the window, {at}"), |state| {
                (state["width"].as_f64(), state["height"].as_f64())
                    == (Some(width as f64), Some(height as f64))
            });
            browser.wait_drawn(&format!("the workspace, {at}"), &canvas);
        }
    }
}

/// Run in every page before its own scripts: takes the File System Access
/// API's pickers away, as Safari and Firefox lack them.
const REMOVE_FILE_ACCESS: &str = "
    for (const name of ['showOpenFilePicker', 'showDirectoryPicker', 'showSaveFilePicker']) {
        delete Window.prototype[name];
        delete window[name];
    }
";

/// What the unsupported-browser page shows, and how it is laid out.
const READ_PAGE: &str = "
    const page = document.getElementById('unsupported');
    const column = page.querySelector('.column');
    const text = el => el ? el.textContent.replace(/\\s+/g, ' ').trim() : null;
    done({
        shown: !page.hidden && getComputedStyle(page).display !== 'none',
        canvas: getComputedStyle(document.getElementById('canvas')).display,
        pickers: typeof window.showOpenFilePicker + ' ' + typeof window.showDirectoryPicker,
        brand: text(page.querySelector('.brand')),
        icon: page.querySelector('.brand img').naturalWidth > 0,
        heading: text(page.querySelector('h1')),
        explanation: text(page.querySelector('.explanation')),
        cards: Array.from(page.querySelectorAll('.cards > li')).map(li => ({
            links: li.querySelectorAll('a').length,
            card: li.firstElementChild.tagName,
            href: li.querySelector('a').href,
            rel: li.querySelector('a').rel,
            title: text(li.querySelector('.title')),
            line: text(li.querySelector('.line')),
        })),
        footer: text(page.querySelector('footer')),
        statement: page.querySelector('footer a').href,
        ifu: (page.querySelector('footer a[href=\"ifu.html\"]') || {}).href || null,
        links: document.querySelectorAll('a').length,
        controls: document.querySelectorAll('button, form, input, select, textarea, [onclick]').length,
        column: column.getBoundingClientRect().width,
        scrollWidth: document.documentElement.scrollWidth,
        width: window.innerWidth,
        height: window.innerHeight,
        background: getComputedStyle(page).backgroundColor,
        resources: performance.getEntriesByType('resource').map(r => r.name),
    });
";

// @req-1.4 @e2e @smoke
// Scenario: A browser without file access gets a warning, not the editor
//   Given the user opens the SigilEdit web address in a browser without the
//     File System Access API
//   Then a warning page appears before the editor loads
//   And it links to Chrome, Edge and the desktop app
//   And it offers no way to continue anyway
#[test]
fn smoke_unsupported_browser_shows_the_warning_and_loads_nothing() {
    let Some(dist) = std::env::var_os("SIGILEDIT_WEB_DIST") else {
        eprintln!(
            "SIGILEDIT_WEB_DIST is not set: the web build's smoke test runs in the pipeline's \
             Web job, which packages the web build and starts ChromeDriver."
        );
        return;
    };
    let driver = std::env::var("SIGILEDIT_CHROMEDRIVER")
        .expect("SIGILEDIT_CHROMEDRIVER names the running ChromeDriver");
    let (address, log) = serve(PathBuf::from(dist));

    // Not `Browser::app` or `state`: both would import the editor.
    let browser = Browser::start(&driver);
    browser.cdp(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": REMOVE_FILE_ACCESS }),
    );
    for (theme, background) in [("light", "rgb(244, 244, 245)"), ("dark", "rgb(22, 22, 23)")] {
        browser.cdp(
            "Emulation.setEmulatedMedia",
            json!({ "features": [{ "name": "prefers-color-scheme", "value": theme }] }),
        );
        browser.open(&format!("{address}/index.html"));

        let start = Instant::now();
        let page = loop {
            let page = browser.run(READ_PAGE, json!([]));
            if page["shown"] == json!(true) && page["icon"] == json!(true) {
                break page;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "the unsupported-browser page shows, {theme}: {page}\n{}",
                browser.console()
            );
            std::thread::sleep(Duration::from_millis(200));
        };

        assert_eq!(page["pickers"], json!("undefined undefined"), "no pickers");
        assert_eq!(page["canvas"], json!("none"), "no editor, {theme}");
        assert_eq!(page["brand"], json!("SigilEdit"));
        assert_eq!(
            page["heading"],
            json!("This browser can't open and save your files")
        );
        assert_eq!(
            page["explanation"],
            json!(
                "SigilEdit on the web needs the File System Access feature, which this browser \
                 doesn't provide. Nothing has been loaded and no files have been read."
            )
        );
        let cards: Vec<(&str, &str)> = page["cards"]
            .as_array()
            .expect("the cards")
            .iter()
            .map(|card| {
                assert_eq!(card["links"], json!(1), "each card is one link: {card}");
                assert_eq!(card["card"], json!("A"), "the card is the link: {card}");
                assert!(
                    card["href"].as_str().unwrap().starts_with("https://"),
                    "{card}"
                );
                assert!(card["rel"].as_str().unwrap().contains("noopener"), "{card}");
                (
                    card["title"].as_str().unwrap(),
                    card["line"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            cards,
            [
                (
                    "Download SigilEdit for Mac or Windows",
                    "Works with local files, no browser needed"
                ),
                ("Get Google Chrome", "Then open this page in Chrome"),
                ("Get Microsoft Edge", "Then open this page in Edge"),
            ]
        );
        assert!(
            page["cards"][1]["href"]
                .as_str()
                .unwrap()
                .contains("google.com/chrome")
        );
        assert!(
            page["cards"][2]["href"]
                .as_str()
                .unwrap()
                .contains("microsoft.com/edge")
        );
        assert_eq!(
            page["footer"],
            json!("Not for clinical use. Read the statement · Instructions for Use")
        );
        assert!(page["statement"].as_str().unwrap().starts_with("https://"));
        // The Instructions for Use, served beside the page.
        assert_eq!(page["ifu"], json!(format!("{address}/ifu.html")), "{page}");
        // Three cards, the statement and the IFU: nothing else to follow,
        // and no control that could open the editor.
        assert_eq!(page["links"], json!(5));
        assert_eq!(page["controls"], json!(0), "no continue anyway");

        // One column of at most 560 px, at the minimum window, with nothing
        // wider than the window, in this theme's colours.
        assert_eq!(
            (page["width"].as_u64(), page["height"].as_u64()),
            (Some(WIDTH), Some(HEIGHT)),
            "the minimum window"
        );
        assert!(page["column"].as_f64().unwrap() <= 560.0, "{page}");
        assert!(page["scrollWidth"].as_u64().unwrap() <= WIDTH, "{page}");
        assert_eq!(page["background"], json!(background), "{theme}");

        // The page loaded only its own files.
        for resource in page["resources"].as_array().unwrap() {
            let resource = resource.as_str().unwrap();
            assert!(resource.starts_with(&address), "{resource}");
        }
    }

    // Nothing of the editor was requested, and nothing was sent.
    let log = log.lock().unwrap();
    assert!(
        log.iter()
            .any(|request| request.path.ends_with("/start.js"))
    );
    for Logged { method, path, body } in log.iter() {
        assert_eq!(method, "GET", "{method} {path}");
        assert_eq!(*body, 0, "no request carries content: {method} {path}");
        assert!(
            !path.ends_with("/sigiledit.js")
                && !path.ends_with(".wasm")
                && !path.contains("/snippets/"),
            "the editor is not loaded: {path}"
        );
    }
}

/// What the page shows with JavaScript turned off, read through the
/// DevTools protocol, which still evaluates when the page's own scripts
/// may not run.
const READ_NOSCRIPT_PAGE: &str = "JSON.stringify((() => {
    const text = el => el ? el.textContent.replace(/\\s+/g, ' ').trim() : null;
    const page = document.querySelector('noscript > main.unsupported');
    const shown = Array.from(document.querySelectorAll('main.unsupported'))
        .filter(main => getComputedStyle(main).display !== 'none');
    return {
        ready: document.readyState,
        shown: shown.length,
        canvas: getComputedStyle(document.getElementById('canvas')).display,
        heading: text(page && page.querySelector('h1')),
        hrefs: page ? Array.from(page.querySelectorAll('a')).map(a => a.href) : [],
        footer: text(page && page.querySelector('footer')),
    };
})())";

// @req-1.4 @e2e @smoke
// Scenario: A browser with JavaScript turned off gets the warning too
//   Given the user opens the SigilEdit web address with JavaScript off
//   Then the warning page appears, with its links
//   And nothing of the editor loads
#[test]
fn smoke_browser_without_javascript_shows_the_warning() {
    let Some(dist) = std::env::var_os("SIGILEDIT_WEB_DIST") else {
        eprintln!(
            "SIGILEDIT_WEB_DIST is not set: the web build's smoke test runs in the pipeline's \
             Web job, which packages the web build and starts ChromeDriver."
        );
        return;
    };
    let driver = std::env::var("SIGILEDIT_CHROMEDRIVER")
        .expect("SIGILEDIT_CHROMEDRIVER names the running ChromeDriver");
    let (address, log) = serve(PathBuf::from(dist));

    let browser = Browser::start(&driver);
    browser.cdp(
        "Emulation.setScriptExecutionDisabled",
        json!({ "value": true }),
    );
    browser.open(&format!("{address}/index.html"));

    let start = Instant::now();
    let page = loop {
        let result = browser.cdp(
            "Runtime.evaluate",
            json!({ "expression": READ_NOSCRIPT_PAGE, "returnByValue": true }),
        );
        let page: Value = result["result"]["value"]
            .as_str()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or(Value::Null);
        if page["ready"] == json!("complete") {
            break page;
        }
        assert!(
            start.elapsed() < PATIENCE,
            "the page loads with JavaScript off: {result}"
        );
        std::thread::sleep(Duration::from_millis(200));
    };

    assert_eq!(page["shown"], json!(1), "one warning shows: {page}");
    assert_eq!(page["canvas"], json!("none"), "no editor: {page}");
    assert_eq!(
        page["heading"],
        json!("This browser can't open and save your files")
    );
    let hrefs: Vec<&str> = page["hrefs"]
        .as_array()
        .expect("the links")
        .iter()
        .map(|href| href.as_str().unwrap())
        .collect();
    // Three cards, the statement, and the Instructions for Use served
    // beside the page.
    let ifu = format!("{address}/ifu.html");
    assert_eq!(
        hrefs.len(),
        5,
        "three cards, the statement and the IFU: {page}"
    );
    assert_eq!(hrefs.last(), Some(&ifu.as_str()), "{page}");
    assert!(
        hrefs[..4].iter().all(|href| href.starts_with("https://")),
        "{page}"
    );
    assert_eq!(
        page["footer"],
        json!("Not for clinical use. Read the statement · Instructions for Use")
    );

    let log = log.lock().unwrap();
    for Logged { method, path, body } in log.iter() {
        assert_eq!(method, "GET", "{method} {path}");
        assert_eq!(*body, 0, "no request carries content: {method} {path}");
        assert!(
            !path.ends_with("/sigiledit.js")
                && !path.ends_with(".wasm")
                && !path.contains("/snippets/"),
            "the editor is not loaded: {path}"
        );
    }
}

/// Run in every page before its own scripts: takes WebGPU away, as a
/// browser without it has no `navigator.gpu`. Whether the pipeline's
/// Chrome offers WebGPU or not, the page then has none.
const REMOVE_WEBGPU: &str = "
    delete Navigator.prototype.gpu;
    delete navigator.gpu;
";

// @req-1.18 @e2e @smoke
// Scenario: The web build without WebGPU still edits tags
//   Given Chrome or Edge with WebGPU turned off
//   When the user opens a file and selects a graphics tab
//   Then the tab shows "Graphics need a GPU with WebGPU support"
//   And tag editing, saving and search still work
#[test]
fn smoke_web_build_without_webgpu_shows_the_message() {
    let Some(dist) = std::env::var_os("SIGILEDIT_WEB_DIST") else {
        eprintln!(
            "SIGILEDIT_WEB_DIST is not set: the web build's smoke test runs in the pipeline's \
             Web job, which packages the web build and starts ChromeDriver."
        );
        return;
    };
    let driver = std::env::var("SIGILEDIT_CHROMEDRIVER")
        .expect("SIGILEDIT_CHROMEDRIVER names the running ChromeDriver");
    let (address, _log) = serve(PathBuf::from(dist));

    let ct = session(DEFAULT_SEED, &SessionSpec::SMALL)
        .into_iter()
        .find(|file| file.name.ends_with(".dcm") && file.name.contains("ct"))
        .expect("a CT in the session");
    let name = Path::new(&ct.name)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let browser = Browser::start(&driver);
    browser.cdp(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": REMOVE_WEBGPU }),
    );
    browser.open(&format!("{address}/index.html"));
    browser.wait_canvas("the statement, without WebGPU", (WIDTH, HEIGHT));
    browser.accept_statement();
    let canvas = browser.wait_canvas("the workspace, without WebGPU", (WIDTH, HEIGHT));
    let has_gpu = browser.run("done('gpu' in navigator);", json!([]));
    assert_eq!(has_gpu, json!(false), "the page has no WebGPU");

    // The user opens a file, then View › Graphics.
    browser.run(SET_UP_FOLDER, json!([name, base64(&ct.bytes)]));
    browser.app("testOpenFolder", json!([]));
    browser.wait("the folder opens", |state| state["files"] == json!(1));
    browser.app("testOpenGraphics", json!([]));
    let state = browser.wait("the Graphics tab shows the panel", |state| {
        state["mainView"] == json!("Graphics") && state["graphicsMissing"] == json!(true)
    });
    assert_eq!(state["files"], json!(1), "{state}");

    // The panel says the page's words, drawn alike in both themes.
    let mut drawn = Vec::new();
    for dark in [false, true] {
        browser.app("testDarkTheme", json!([dark]));
        browser.wait("the theme", |state| state["dark"] == json!(dark));
        let text = browser.app("testGraphicsPanelText", json!([]));
        let panel: Value = serde_json::from_str(text.as_str().expect("the panel's text"))
            .expect("the panel's text as JSON");
        assert_eq!(
            panel["heading"],
            json!("Graphics need a GPU with WebGPU support"),
            "dark {dark}"
        );
        assert_eq!(
            panel["body"],
            json!(
                "This browser has no WebGPU. Tags, search, saving and de-identification still work."
            ),
            "dark {dark}"
        );
        browser.wait_drawn(&format!("the Graphics tab, dark {dark}"), &canvas);
        drawn.push(panel);
    }
    assert_eq!(drawn[0], drawn[1], "the panel is the same in both themes");
    assert_eq!(drawn[0]["panel"], json!("#141416"));

    // Tag editing and saving still work.
    browser.app("testEdit", json!([INSTITUTION_NAME, NEW_VALUE]));
    browser.wait("the edit is pending", |state| state["pending"] == json!(1));
    browser.app("testSave", json!([]));
    let saved = browser.wait("the save ends", |state| {
        state["saveError"] != json!("")
            || (state["pending"] == json!(0) && state["saveOpen"] == json!(false))
    });
    assert_eq!(saved["saveError"], json!(""), "the save succeeds");
    let files = browser.run(READ_BACK, json!([]));
    let saved = unbase64(
        files[format!("{FOLDER}/{name}")]
            .as_str()
            .expect("the saved file"),
    );
    assert_eq!(text(&saved, INSTITUTION_NAME), NEW_VALUE);

    // Search still works (PR 411's review): Find in All Files finds the
    // value just saved.
    browser.app("testSearch", json!([NEW_VALUE]));
    let found = browser.wait("the search finds the saved value", |state| {
        state["mainView"] == json!("Find")
            && state["findValues"]
                .as_array()
                .is_some_and(|values| values.iter().any(|value| value == &json!(NEW_VALUE)))
    });
    assert_eq!(found["files"], json!(1), "{found}");
}
