// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The web build (requirement 1.3): the same app, compiled to WebAssembly
//! and served as static files, opening and saving the user's files through
//! the browser's File System Access API. There is no server code: every
//! file is read from and written to the user's own folders, and no request
//! carries file content.
//!
//! - [`web_main`] starts the app when the page loads, as `main.rs` does on
//!   the desktop, with no settings file and no recovery file.
//! - [`WebFiles`] is the session's [`Disk`]: the folders and files the user
//!   picked, read into a [`WebVolume`], and their browser handles. The save
//!   engine runs on the volume; [`Disk::persist`] then writes the save to
//!   the user's folders with [`flush`], which puts them back as they were
//!   when a step fails.
//! - [`WebPicker`] opens files and folders with the browser's own pickers
//!   (`showOpenFilePicker`, `showDirectoryPicker`), never a native dialog,
//!   and reads what is picked into the volume before it opens.
//!
//! The browser's refusals (permission denied, a file or folder gone) are
//! [`io::Error`]s of the kinds the desktop's disk gives, shown in the
//! existing error dialogs. Handles are not kept across a reload: after one,
//! nothing is open.
//!
//! With the `web-test-hook` feature, for the smoke test only, a folder the
//! page puts in `window.__sigiledit_test_dir` is used in place of the
//! folder picker, and a few `test…` functions drive the app. The published
//! build is made without it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use sigiledit_model::open::BACKUP_FOLDER;
use sigiledit_model::{FileSource, FileStamp};
use sigiledit_save::SaveFs;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::disk::{Disk, Persisted};
use crate::launch::Launch;
use crate::session::{FolderPicked, Picked, Picker};
use crate::web_fs::{FlushSink, Loaded, WebVolume, flush};

#[wasm_bindgen(module = "/web/sigiledit-fs.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = pickDirectory)]
    async fn pick_directory() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = pickFiles)]
    async fn pick_files() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = ensureWritable)]
    async fn ensure_writable(handle: &JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = handleName)]
    fn handle_name(handle: &JsValue) -> String;
    #[wasm_bindgen(catch, js_name = readFile)]
    async fn read_file(handle: &JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = readTree)]
    async fn read_tree(
        dir: &JsValue,
        listed_only: &str,
        start_listed_only: bool,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = folderAt)]
    async fn folder_at(root: &JsValue, path: &js_sys::Array) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = resolveIn)]
    async fn resolve_in(root: &JsValue, handle: &JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = createFolder)]
    async fn create_folder(dir: &JsValue, name: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = fileIn)]
    async fn file_in(dir: &JsValue, name: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = createFile)]
    async fn create_file(
        dir: &JsValue,
        name: &str,
        bytes: &js_sys::Uint8Array,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = writeFile)]
    async fn write_file(
        handle: &JsValue,
        bytes: &js_sys::Uint8Array,
        size: f64,
        last_modified: f64,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = removeFile)]
    async fn remove_file(
        dir: &JsValue,
        name: &str,
        size: f64,
        last_modified: f64,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = removeFolder)]
    async fn remove_folder(dir: &JsValue, name: &str) -> Result<JsValue, JsValue>;
}

/// The name of the root that files picked with File › Open File… go in:
/// the browser gives the files, not the folder they are in.
pub const PICKED_FILES: &str = "Opened files";

/// Why a change beside files opened alone cannot be written.
const NO_FOLDER_ACCESS: &str = "the browser gave access to the opened files only, not to \
     their folder: open the folder instead, or turn off backups";

thread_local! {
    /// The app, for as long as the page is open: the event loop runs on
    /// after [`web_main`] returns.
    static APP: RefCell<Option<Launch>> = const { RefCell::new(None) };
}

/// Starts the app when the page loads: the "Not for clinical use"
/// statement, then the workspace, with no settings file and no recovery
/// file.
#[wasm_bindgen(start)]
pub fn web_main() -> Result<(), JsValue> {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&info.to_string().into());
    }));
    let launch = crate::launch(None, None).map_err(js_error)?;
    launch.show().map_err(js_error)?;
    APP.with(|app| *app.borrow_mut() = Some(launch));
    // In the browser the event loop is handed to the page and this returns.
    slint::run_event_loop().map_err(js_error)
}

fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}

/// Gives the workspace window a canvas of its own: the statement's canvas
/// is hidden and renamed, and a new `canvas` put after it, which the next
/// window takes.
pub(crate) fn new_canvas_for_next_window() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(old) = document.get_element_by_id("canvas") else {
        return;
    };
    let Ok(new) = old.clone_node() else {
        return;
    };
    old.set_id("statement-canvas");
    // Inline, as the page's own style shows every canvas.
    let _ = old.set_attribute("style", "display: none");
    if let Ok(new) = wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(new) {
        new.set_id("canvas");
        let _ = old.after_with_node_1(&new);
    }
}

/// The browser's error as an [`io::Error`]: permission denied as
/// [`io::ErrorKind::PermissionDenied`], a file or folder gone as
/// [`io::ErrorKind::NotFound`], each with the browser's message.
fn io_error(error: JsValue) -> io::Error {
    let field = |name: &str| {
        js_sys::Reflect::get(&error, &name.into())
            .ok()
            .and_then(|value| value.as_string())
    };
    let name = field("name").unwrap_or_default();
    let message = field("message")
        .or_else(|| error.as_string())
        .unwrap_or_else(|| "the browser refused".to_owned());
    let kind = match name.as_str() {
        "NotAllowedError" | "SecurityError" => io::ErrorKind::PermissionDenied,
        "NotFoundError" | "InvalidStateError" => io::ErrorKind::NotFound,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, message)
}

/// Whether the user cancelled the browser's picker.
fn cancelled(error: &JsValue) -> bool {
    js_sys::Reflect::get(error, &"name".into())
        .ok()
        .and_then(|name| name.as_string())
        .is_some_and(|name| name == "AbortError")
}

/// Milliseconds since 1970, as the browser gives a modification time.
fn time_of(millis: f64) -> Option<SystemTime> {
    (millis > 0.0).then(|| SystemTime::UNIX_EPOCH + Duration::from_millis(millis as u64))
}

/// The size and time arguments of a stamp check: `-1` when there is none.
fn stamp_args(stamp: Option<FileStamp>) -> (f64, f64) {
    match stamp {
        Some(stamp) => (
            stamp.len as f64,
            stamp
                .modified
                .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0.0, |time| time.as_millis() as f64),
        ),
        None => (-1.0, 0.0),
    }
}

fn number(array: &js_sys::Array, index: u32) -> f64 {
    array.get(index).as_f64().unwrap_or(0.0)
}

/// The folder `handle` walked whole, each entry with its path from the
/// folder down. With `listed_only`, the folder is inside a backup folder,
/// so its files are listed but not read, as when the backup folder is.
async fn read_entries(handle: &JsValue, listed_only: bool) -> io::Result<Vec<(PathBuf, Loaded)>> {
    let entries: js_sys::Array = read_tree(handle, &BACKUP_FOLDER.to_lowercase(), listed_only)
        .await
        .map_err(io_error)?
        .unchecked_into();
    Ok(entries
        .iter()
        .map(|entry| {
            let entry: js_sys::Array = entry.unchecked_into();
            let path = js_sys::Array::from(&entry.get(0))
                .iter()
                .filter_map(|name| name.as_string())
                .collect::<PathBuf>();
            let modified = time_of(number(&entry, 4));
            let item = match entry.get(1).as_string().as_deref() {
                Some("folder") => Loaded::Folder,
                Some("file") => Loaded::File {
                    bytes: js_sys::Uint8Array::from(entry.get(2)).to_vec(),
                    modified,
                },
                _ => Loaded::Unread {
                    len: number(&entry, 3) as u64,
                    modified,
                },
            };
            (path, item)
        })
        .collect())
}

/// What a root of the volume was picked as.
enum Root {
    /// A folder, by its handle.
    Folder(JsValue),
    /// Files picked one by one, by name: they can be replaced, but nothing
    /// else can be written beside them.
    Files(BTreeMap<String, JsValue>),
}

struct WebFilesInner {
    volume: Arc<WebVolume>,
    roots: RefCell<Vec<(PathBuf, Root)>>,
}

/// The files the user picked in the browser: see the module documentation.
#[derive(Clone)]
pub struct WebFiles(Rc<WebFilesInner>);

impl Default for WebFiles {
    fn default() -> Self {
        Self::new()
    }
}

impl WebFiles {
    /// Nothing picked yet.
    pub fn new() -> Self {
        WebFiles(Rc::new(WebFilesInner {
            volume: Arc::new(WebVolume::new()),
            roots: RefCell::new(Vec::new()),
        }))
    }

    /// Reads the folder `handle` into the volume, asking for permission to
    /// change it, and returns its path there. A folder inside one already
    /// read (or that one itself) is read again in place, and its path in
    /// that one is returned: it then holds what is on disk now, and a file
    /// changed outside the app has its new stamp, so the next save offers
    /// *Reload and re-apply edits* for it instead of failing. With
    /// `for_writing`, a folder that holds one already read is refused, so
    /// a copy can never replace an opened file reached another way.
    async fn add_folder(&self, handle: JsValue, for_writing: bool) -> io::Result<PathBuf> {
        ensure_writable(&handle).await.map_err(io_error)?;
        let folders: Vec<(PathBuf, JsValue)> = self
            .0
            .roots
            .borrow()
            .iter()
            .filter_map(|(path, root)| match root {
                Root::Folder(root) => Some((path.clone(), root.clone())),
                Root::Files(_) => None,
            })
            .collect();
        for (path, root) in &folders {
            let inside = resolve_in(root, &handle).await.map_err(io_error)?;
            if let Ok(names) = inside.dyn_into::<js_sys::Array>() {
                let names: Vec<String> = names.iter().filter_map(|name| name.as_string()).collect();
                let at = names
                    .iter()
                    .fold(path.clone(), |path, name| path.join(name));
                // Read again, so what is shown and saved is what is on disk
                // now, not what was read the first time.
                let in_backups = names.iter().any(|name| WebVolume::listed_only(name));
                let entries = read_entries(&handle, in_backups).await?;
                self.0.volume.reload(
                    &at,
                    entries
                        .into_iter()
                        .map(|(path, item)| (at.join(path), item))
                        .collect(),
                );
                return Ok(at);
            }
            if for_writing {
                let holds = resolve_in(&handle, root).await.map_err(io_error)?;
                if !holds.is_null() && !holds.is_undefined() {
                    return Err(io::Error::other(
                        "this folder holds a folder you opened; choose another",
                    ));
                }
            }
        }
        let entries = read_entries(&handle, false).await?;
        let root = self.0.volume.new_root(&handle_name(&handle));
        for (path, item) in entries {
            self.0.volume.load(&root.join(path), item);
        }
        self.0
            .roots
            .borrow_mut()
            .push((root.clone(), Root::Folder(handle)));
        Ok(root)
    }

    /// Reads the files `handles` into the volume, under a root of their
    /// own, and returns their paths there.
    async fn add_files(&self, handles: js_sys::Array) -> io::Result<Vec<PathBuf>> {
        let mut read = Vec::new();
        for handle in handles.iter() {
            ensure_writable(&handle).await.map_err(io_error)?;
            let file: js_sys::Array = read_file(&handle).await.map_err(io_error)?.unchecked_into();
            read.push((handle_name(&handle), handle, file));
        }
        let root = self.0.volume.new_root(PICKED_FILES);
        let mut named = BTreeMap::new();
        let mut paths = Vec::new();
        for (name, handle, file) in read {
            let path = root.join(&name);
            self.0.volume.load(
                &path,
                Loaded::File {
                    bytes: js_sys::Uint8Array::from(file.get(0)).to_vec(),
                    modified: time_of(number(&file, 2)),
                },
            );
            named.insert(name, handle);
            paths.push(path);
        }
        self.0.roots.borrow_mut().push((root, Root::Files(named)));
        Ok(paths)
    }

    /// The root `path` is under, its handle, and the names from the root
    /// down to `path`.
    fn locate(&self, path: &Path) -> io::Result<(PathBuf, RootHandle, Vec<String>)> {
        let roots = self.0.roots.borrow();
        let (root, handle) = roots
            .iter()
            .find(|(root, _)| path.starts_with(root))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not in a folder you opened"))?;
        let names = path
            .strip_prefix(root)
            .unwrap_or(path)
            .components()
            .filter_map(|component| match component {
                Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        let handle = match handle {
            Root::Folder(handle) => RootHandle::Folder(handle.clone()),
            Root::Files(files) => RootHandle::Files(files.clone()),
        };
        Ok((root.clone(), handle, names))
    }

    /// The folder holding `path`, and the name of `path` in it; fails for
    /// a path beside files opened alone.
    async fn folder_of(&self, path: &Path) -> io::Result<(JsValue, String)> {
        let (_, handle, mut names) = self.locate(path)?;
        let name = names
            .pop()
            .ok_or_else(|| io::Error::other("a folder you opened cannot be changed"))?;
        match handle {
            RootHandle::Folder(root) => {
                let parents = names.iter().map(JsValue::from).collect::<js_sys::Array>();
                let folder = folder_at(&root, &parents).await.map_err(io_error)?;
                Ok((folder, name))
            }
            RootHandle::Files(_) => Err(io::Error::other(NO_FOLDER_ACCESS)),
        }
    }

    /// Writes the save on the volume to the user's folders, after asking
    /// again for permission to change each folder it touches.
    async fn flush_changes(&self) -> Result<Vec<(PathBuf, FileStamp)>, String> {
        let steps = self.0.volume.changes();
        let mut asked = Vec::new();
        for step in &steps {
            let Ok((root, handle, _)) = self.locate(step.path()) else {
                continue;
            };
            if asked.contains(&root) {
                continue;
            }
            asked.push(root);
            let handles = match handle {
                RootHandle::Folder(handle) => vec![handle],
                RootHandle::Files(files) => files.into_values().collect(),
            };
            for handle in handles {
                if let Err(error) = ensure_writable(&handle).await {
                    return Err(format!(
                        "Couldn't save: {}. No file was changed, and your edits are still pending.",
                        io_error(error)
                    ));
                }
            }
        }
        flush(&steps, &WebSink(self.clone()))
            .await
            .map_err(|error| {
                self.0.volume.restamp(&error.put_back);
                error.to_string()
            })
    }
}

/// A root's handle, cloned out of the list so no borrow is held across an
/// await.
enum RootHandle {
    Folder(JsValue),
    Files(BTreeMap<String, JsValue>),
}

impl Disk for WebFiles {
    fn files(&self) -> Arc<dyn FileSource> {
        self.0.volume.clone()
    }

    fn save_fs(&self) -> &dyn SaveFs {
        &*self.0.volume
    }

    fn persist(&self, done: Persisted) {
        if self.0.volume.changes().is_empty() {
            done(Ok(()));
            return;
        }
        let files = self.clone();
        spawn_local(async move {
            match files.flush_changes().await {
                Ok(written) => {
                    files.0.volume.commit(&written);
                    done(Ok(()));
                }
                Err(reason) => {
                    files.0.volume.rollback();
                    done(Err(reason));
                }
            }
        });
    }

    /// Nothing of a failed save reached the user's folders: the volume
    /// goes back to what is there.
    fn give_up(&self) -> bool {
        self.0.volume.rollback();
        true
    }
}

/// The user's folders, as [`flush`] writes them.
struct WebSink(WebFiles);

impl FlushSink for WebSink {
    async fn create_folder(&self, path: &Path) -> io::Result<()> {
        let (folder, name) = self.0.folder_of(path).await?;
        create_folder(&folder, &name).await.map_err(io_error)?;
        Ok(())
    }

    async fn create_file(&self, path: &Path, bytes: &[u8]) -> io::Result<Option<FileStamp>> {
        let (folder, name) = self.0.folder_of(path).await?;
        // A copy, which the browser may read after this memory has moved.
        let bytes = js_sys::Uint8Array::from(bytes);
        let stamp: js_sys::Array = create_file(&folder, &name, &bytes)
            .await
            .map_err(io_error)?
            .unchecked_into();
        Ok(Some(FileStamp {
            len: number(&stamp, 0) as u64,
            modified: time_of(number(&stamp, 1)),
        }))
    }

    async fn write(
        &self,
        path: &Path,
        bytes: &[u8],
        before: Option<FileStamp>,
    ) -> io::Result<Option<FileStamp>> {
        let (_, handle, names) = self.0.locate(path)?;
        let file = match (handle, names.as_slice()) {
            (RootHandle::Files(files), [name]) => files
                .get(name)
                .cloned()
                .ok_or_else(|| io::Error::other(NO_FOLDER_ACCESS))?,
            _ => {
                let (folder, name) = self.0.folder_of(path).await?;
                file_in(&folder, &name).await.map_err(io_error)?
            }
        };
        let (size, last_modified) = stamp_args(before);
        // A copy, which the browser may read after this memory has moved.
        let bytes = js_sys::Uint8Array::from(bytes);
        let stamp: js_sys::Array = write_file(&file, &bytes, size, last_modified)
            .await
            .map_err(io_error)?
            .unchecked_into();
        Ok(Some(FileStamp {
            len: number(&stamp, 0) as u64,
            modified: time_of(number(&stamp, 1)),
        }))
    }

    async fn remove_file(&self, path: &Path, before: Option<FileStamp>) -> io::Result<()> {
        let (folder, name) = self.0.folder_of(path).await?;
        let (size, last_modified) = stamp_args(before);
        remove_file(&folder, &name, size, last_modified)
            .await
            .map_err(io_error)?;
        Ok(())
    }

    async fn remove_folder(&self, path: &Path) -> io::Result<()> {
        let (folder, name) = self.0.folder_of(path).await?;
        remove_folder(&folder, &name).await.map_err(io_error)?;
        Ok(())
    }
}

/// A folder from the browser's picker, or, with the `web-test-hook`
/// feature, from the page's test hook when it gives one.
async fn choose_directory() -> Result<JsValue, JsValue> {
    #[cfg(feature = "web-test-hook")]
    {
        let hooked = test_hook::test_directory();
        if !hooked.is_null() && !hooked.is_undefined() {
            return wasm_bindgen_futures::JsFuture::from(js_sys::Promise::resolve(&hooked)).await;
        }
    }
    pick_directory().await
}

/// Opens what the user follows in a new tab (story 1052): Help ›
/// Instructions for Use, and the About box's links. Only what
/// [`crate::web_support::opens_in_new_tab`] allows; the browser has no
/// file manager to show a file in.
#[derive(Clone, Copy, Debug, Default)]
pub struct NewTab;

impl crate::links::LinkOpener for NewTab {
    fn open(&self, url: &str) {
        if !crate::web_support::opens_in_new_tab(url) {
            return;
        }
        if let Some(window) = web_sys::window() {
            // Nothing to tell the user if the browser blocks the tab.
            let _ = window.open_with_url_and_target_and_features(url, "_blank", "noopener");
        }
    }

    fn show_in_folder(&self, _file: &std::path::Path) {}
}

/// The browser's pickers: see the module documentation. The pickers that
/// stay desktop-only (Private Dictionaries, CSV, change log and report
/// exports) pick nothing here; their commands are disabled.
#[derive(Clone, Default)]
pub struct WebPicker(pub WebFiles);

impl WebPicker {
    /// Picks a folder and reads it into the volume, then calls `done` with
    /// its path; with nothing when the user cancels.
    fn folder_then(&self, for_writing: bool, done: FolderPicked) {
        let files = self.0.clone();
        spawn_local(async move {
            let handle = match choose_directory().await {
                Ok(handle) => handle,
                Err(error) if cancelled(&error) => return done(Ok(None)),
                Err(error) => return done(Err(io_error(error).to_string())),
            };
            done(
                files
                    .add_folder(handle, for_writing)
                    .await
                    .map(Some)
                    .map_err(|error| error.to_string()),
            );
        });
    }
}

impl Picker for WebPicker {
    fn pick_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_folder(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_dicomdir(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_private_dictionary(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn pick_csv_save(&self) -> Option<PathBuf> {
        None
    }

    fn pick_files_then(&self, done: Picked) {
        let files = self.0.clone();
        spawn_local(async move {
            let handles = match pick_files().await {
                Ok(handles) => js_sys::Array::from(&handles),
                Err(error) if cancelled(&error) => return done(Ok(Vec::new())),
                Err(error) => return done(Err(io_error(error).to_string())),
            };
            done(
                files
                    .add_files(handles)
                    .await
                    .map_err(|error| error.to_string()),
            );
        });
    }

    fn pick_folder_then(&self, done: Picked) {
        self.folder_then(
            false,
            Box::new(move |picked| done(picked.map(|folder| folder.into_iter().collect()))),
        );
    }

    /// A DICOMDIR references files beside it, so its folder is picked: the
    /// DICOMDIR at the top of the folder is opened.
    fn pick_dicomdir_then(&self, done: Picked) {
        let volume = self.0.0.volume.clone();
        self.folder_then(
            false,
            Box::new(move |picked| {
                done(picked.map(|folder| {
                    folder
                        .map(|folder| {
                            let found = FileSource::list(&*volume, &folder)
                                .unwrap_or_default()
                                .into_iter()
                                .find(|path| {
                                    path.file_name().is_some_and(|name| {
                                        name.to_string_lossy().eq_ignore_ascii_case("DICOMDIR")
                                    })
                                });
                            found.unwrap_or_else(|| folder.join("DICOMDIR"))
                        })
                        .into_iter()
                        .collect()
                }))
            }),
        );
    }

    fn pick_output_folder_then(&self, done: FolderPicked) {
        self.folder_then(true, done);
    }

    fn pick_backup_folder_then(&self, done: FolderPicked) {
        self.folder_then(true, done);
    }
}

/// Today in local time, `YYYY-MM-DD`, from the browser's clock.
pub(crate) fn today() -> String {
    let now = js_sys::Date::new_0();
    format!(
        "{:04}-{:02}-{:02}",
        now.get_full_year(),
        now.get_month() + 1,
        now.get_date()
    )
}

/// Now as the change log records it, in local time with its offset, and
/// as its file is named, in UTC: see [`crate::change_log::now`].
pub(crate) fn change_log_now() -> (String, String) {
    let now = js_sys::Date::new_0();
    // The browser gives the offset as minutes behind UTC.
    let offset = -(now.get_timezone_offset() as i64);
    let sign = if offset < 0 { '-' } else { '+' };
    let local = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
        now.get_full_year(),
        now.get_month() + 1,
        now.get_date(),
        now.get_hours(),
        now.get_minutes(),
        now.get_seconds(),
        offset.abs() / 60,
        offset.abs() % 60
    );
    let utc = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.get_utc_full_year(),
        now.get_utc_month() + 1,
        now.get_utc_date(),
        now.get_utc_hours(),
        now.get_utc_minutes(),
        now.get_utc_seconds()
    );
    (local, utc)
}

/// The smoke test's hook and the functions it drives the app with. Only in
/// a build with the `web-test-hook` feature; the published build has none.
#[cfg(feature = "web-test-hook")]
mod test_hook {
    use sigiledit_model::{CommandKind, Edit, ElementPath, Source};
    use slint::{ComponentHandle, Model};
    use wasm_bindgen::prelude::*;

    use super::APP;

    #[wasm_bindgen(
        inline_js = "export function testDirectory() { return window.__sigiledit_test_dir ?? null; }"
    )]
    extern "C" {
        /// The folder the test page gives, or null.
        #[wasm_bindgen(js_name = testDirectory)]
        pub(super) fn test_directory() -> JsValue;
    }

    /// Runs `act` with the workspace's session, once it is open.
    fn with_session<T>(act: impl FnOnce(&crate::Session) -> T) -> Result<T, JsValue> {
        APP.with(|app| {
            let app = app.borrow();
            let launch = app.as_ref().ok_or("the app has not started")?;
            let session = launch.session();
            let session = session.as_ref().ok_or("the workspace is not open")?;
            Ok(act(session))
        })
    }

    /// Ticks "I understand" and accepts the statement, as the user does.
    #[wasm_bindgen(js_name = testAcceptStatement)]
    pub fn accept_statement() {
        APP.with(|app| {
            if let Some(statement) = app.borrow().as_ref().and_then(|app| app.statement()) {
                statement.set_understood(true);
                statement.invoke_accept();
            }
        });
    }

    /// File › Open Folder…, which takes the test page's folder.
    #[wasm_bindgen(js_name = testOpenFolder)]
    pub fn open_folder() -> Result<(), JsValue> {
        with_session(|session| session.window().invoke_open_folder())
    }

    /// Sets the tag `tag` of the first file open to `value`, through the
    /// command the tag table applies.
    #[wasm_bindgen(js_name = testEdit)]
    pub fn edit(tag: u32, value: &str) -> Result<(), JsValue> {
        with_session(|session| {
            let file = session
                .workspace()
                .files()
                .first()
                .map(|file| file.id)
                .ok_or("no file is open")?;
            session
                .apply(
                    CommandKind::SetValue,
                    vec![Edit::set_value(file, ElementPath::top(tag), value)],
                    Source::User,
                )
                .map(drop)
                .map_err(|error| format!("{error:?}"))
        })?
        .map_err(JsValue::from)
    }

    /// File › Save, then the dialog's primary button.
    #[wasm_bindgen(js_name = testSave)]
    pub fn save() -> Result<(), JsValue> {
        with_session(|session| {
            let window = session.window();
            window.invoke_save_requested();
            window.invoke_save_confirmed();
        })
    }

    /// The moon/sun switch until the theme is dark, or light.
    #[wasm_bindgen(js_name = testDarkTheme)]
    pub fn dark_theme(dark: bool) -> Result<(), JsValue> {
        with_session(|session| {
            let window = session.window();
            if window.get_dark_in_effect() != dark {
                window.invoke_toggle_dark_theme();
            }
        })
    }

    /// View › Graphics: shows the Graphics tab, which in a browser without
    /// WebGPU shows the no-WebGPU panel in place of its viewports.
    #[wasm_bindgen(js_name = testOpenGraphics)]
    pub fn open_graphics() -> Result<(), JsValue> {
        with_session(|session| session.window().invoke_open_graphics())
    }

    /// View › Beam's-Eye View: shows the beam's-eye view (SE-78), on the
    /// first beam of the first open plan with beams, or saying there is
    /// none.
    #[wasm_bindgen(js_name = testOpenBeamsEye)]
    pub fn open_beams_eye() -> Result<(), JsValue> {
        with_session(|session| session.window().invoke_open_beams_eye())
    }

    /// View › Find in All Files, then a search for `text`, as the user
    /// types it in the search box.
    #[wasm_bindgen(js_name = testSearch)]
    pub fn search(text: &str) -> Result<(), JsValue> {
        with_session(|session| {
            let window = session.window();
            window.invoke_open_find();
            window.invoke_find_search(text.into());
        })
    }

    /// The no-WebGPU panel's texts and colours, as JSON, as it draws them
    /// in the theme in effect: the canvas cannot be read back as text.
    #[wasm_bindgen(js_name = testGraphicsPanelText)]
    pub fn graphics_panel_text() -> Result<String, JsValue> {
        with_session(|session| {
            let window = session.window();
            let style = window.global::<crate::ui::NoWebGpuStyle>();
            let tokens = window.global::<crate::ui::Tokens>();
            let hex = |color: slint::Color| {
                format!(
                    "#{:02X}{:02X}{:02X}",
                    color.red(),
                    color.green(),
                    color.blue()
                )
            };
            serde_json::json!({
                "heading": style.get_heading().to_string(),
                "body": style.get_body().to_string(),
                "panel": hex(tokens.get_no_webgpu_panel()),
                "headingColor": hex(tokens.get_viewport_text()),
                "bodyColor": hex(tokens.get_viewport_muted()),
            })
            .to_string()
        })
    }

    /// What the test checks, as JSON: the files open, the pending changes,
    /// whether the save dialog is open and its error, the status bar, the
    /// theme, the window's size, the view shown, whether the Graphics tab
    /// shows the no-WebGPU panel, and the values of the Find view's rows.
    #[wasm_bindgen(js_name = testState)]
    pub fn state() -> Result<String, JsValue> {
        with_session(|session| {
            let window = session.window();
            let size = window
                .window()
                .size()
                .to_logical(window.window().scale_factor());
            serde_json::json!({
                "files": session.workspace().files().len(),
                "pending": session.workspace().pending().len(),
                "saveOpen": window.get_save_open(),
                "saveError": window.get_save_error().to_string(),
                "status": window.get_status_left().to_string(),
                "dark": window.get_dark_in_effect(),
                "width": size.width,
                "height": size.height,
                "mainView": format!("{:?}", window.get_main_view()),
                "graphicsMissing": window.get_webgpu_missing(),
                "findValues": window
                    .get_find_rows()
                    .iter()
                    .map(|row| row.value.to_string())
                    .collect::<Vec<_>>(),
            })
            .to_string()
        })
    }
}
