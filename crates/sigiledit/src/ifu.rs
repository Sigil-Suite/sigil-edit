// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Help › Instructions for Use (story 1052): the IFU of this build, opened
//! offline. The build script renders `docs/ifu` into one self-contained
//! HTML file (`tools/ifu`), images inline, which the desktop builds carry
//! in the binary ([`HTML`]).
//!
//! On the desktop, opening it writes that file to the temporary folder as
//! `SigilEdit-IFU-<version>.html` and hands it to the system's browser
//! through the [`LinkOpener`], as Window › Job History's *Report* does with
//! its file. The web build serves the same file beside its `index.html` as
//! `ifu.html` (`ci/web/package.sh`), and opens it in a new tab. Nothing is
//! fetched from a network either way.
//!
//! The first-launch statement links to it too, and Help › About SigilEdit
//! links to it and to the Sigil Factory site ([`FACTORY_URL`]).

use crate::links::LinkOpener;

pub use sigiledit_facts::{BUILT_BY, FACTORY_URL, IFU_TITLE, WEB_IFU_FILE, ifu_file_name};

/// This build's IFU, as one HTML file.
#[cfg(not(target_arch = "wasm32"))]
pub const HTML: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ifu.html"));

/// The name of this build's IFU file: `SigilEdit-IFU-<version>.html`.
pub fn file_name() -> String {
    ifu_file_name(env!("CARGO_PKG_VERSION"))
}

/// Writes this build's IFU into `dir` as [`file_name`], unless the file
/// there already holds it, and gives its path.
///
/// The copy is written whole under a name of its own in `dir`, made with
/// `create_new`, and then renamed onto [`file_name`]. A rename replaces
/// whatever is at the name, a link included, without following it, so a
/// link left at the name in a shared temporary folder is never written
/// through. Another copy of the app writing the same file at the same
/// moment never sees, or removes, a half-written file: a reader finds the
/// old file or a whole new one.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_copy(dir: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let path = dir.join(file_name());
    let current = || {
        std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
            && std::fs::read(&path).is_ok_and(|bytes| bytes == HTML)
    };
    if current() {
        return Ok(path);
    }
    let partial = loop {
        let partial = dir.join(format!(
            ".{}.{}-{}.partial",
            file_name(),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
        {
            Ok(mut file) => {
                let written = file.write_all(HTML).and_then(|()| file.sync_all());
                // Closed before the rename: Windows cannot rename an open file.
                drop(file);
                if let Err(error) = written {
                    let _ = std::fs::remove_file(&partial);
                    return Err(error);
                }
                break partial;
            }
            // Left by an earlier run of a process with the same id.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    };
    // On Windows a rename onto a file that is open fails: another writer
    // may be reading the file there for a moment, or a browser may hold it
    // open. A whole copy there is as good as this one.
    let mut tries = 0;
    let outcome = loop {
        match std::fs::rename(&partial, &path) {
            Ok(()) => break Ok(path),
            Err(_) if current() => break Ok(path),
            Err(error) if tries == 4 => break Err(error),
            Err(_) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    };
    // Gone after a rename; left when another writer's copy was taken.
    let _ = std::fs::remove_file(&partial);
    outcome
}

/// The folder the desktop writes its copy of the IFU to: the temporary
/// folder. Each test thread has a folder of its own, so the tests that open
/// the IFU never share one file.
#[cfg(not(target_arch = "wasm32"))]
pub fn folder() -> std::path::PathBuf {
    #[cfg(test)]
    {
        TEST_FOLDER.with(Clone::clone)
    }
    #[cfg(not(test))]
    {
        std::env::temp_dir()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    static TEST_FOLDER: std::path::PathBuf = {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-ifu-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("the test's IFU folder");
        dir
    };
}

/// What [`open`] hands the link opener: on the desktop, the IFU written to
/// `dir`; in the web build, the IFU served beside the page.
#[cfg(not(target_arch = "wasm32"))]
pub fn target(dir: &std::path::Path) -> std::io::Result<String> {
    Ok(write_copy(dir)?.to_string_lossy().into_owned())
}

/// What [`open`] hands the link opener in the web build: the IFU served
/// beside the page, which opens in a new tab.
#[cfg(target_arch = "wasm32")]
pub fn target() -> String {
    WEB_IFU_FILE.to_owned()
}

/// Opens this build's IFU through `links`: in the system browser on the
/// desktop, in a new tab in the web build. On the desktop, a copy that
/// cannot be written is reported on standard error, and nothing opens.
pub fn open(links: &dyn LinkOpener) {
    #[cfg(not(target_arch = "wasm32"))]
    match target(&folder()) {
        Ok(target) => links.open(&target),
        Err(error) => eprintln!("SigilEdit could not write its Instructions for Use: {error}"),
    }
    #[cfg(target_arch = "wasm32")]
    links.open(&target());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_named_by_this_version() {
        assert_eq!(
            file_name(),
            format!("SigilEdit-IFU-{}.html", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(WEB_IFU_FILE, "ifu.html");
    }

    // The bundled IFU is the one HTML file of this version: self-contained,
    // with its images inline and nothing to load.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_bundled_ifu_is_one_self_contained_page() {
        let html = std::str::from_utf8(HTML).expect("UTF-8");
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains(env!("CARGO_PKG_VERSION")));
        assert!(html.contains("data:image/png;base64,"));
        assert!(html.contains("default-src 'none'"));
        assert!(!html.contains("src=\"http"));
        assert!(html.contains(crate::statement::HEADING));
    }

    // A copy is written once, kept while it holds this build's IFU, and
    // replaced afresh when it holds anything else.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_copy_is_written_and_replaced_when_stale() {
        let dir = std::env::temp_dir().join(format!("sigiledit-ifu-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = write_copy(&dir).unwrap();
        assert_eq!(path, dir.join(file_name()));
        assert_eq!(std::fs::read(&path).unwrap(), HTML);
        assert_eq!(write_copy(&dir).unwrap(), path);
        std::fs::write(&path, "stale").unwrap();
        write_copy(&dir).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), HTML);
        // Nothing is left beside it.
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from(file_name())]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Writers on many threads at once, into a folder that starts with a
    // stale copy: each gets the path of a whole copy, never a half-written
    // one, and none fails.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn writers_at_once_each_get_a_whole_copy() {
        let dir = std::env::temp_dir().join(format!("sigiledit-ifu-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file_name()), "stale").unwrap();
        let writers: Vec<_> = (0..8)
            .map(|_| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    let path = write_copy(&dir).expect("the copy is written");
                    std::fs::read(&path).expect("the copy is read") == HTML
                })
            })
            .collect();
        for writer in writers {
            assert!(writer.join().unwrap(), "a writer read a whole copy");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // A symbolic link left at the name is replaced, not written through.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_name_is_replaced_not_followed() {
        let dir = std::env::temp_dir().join(format!("sigiledit-ifu-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "keep").unwrap();
        std::os::unix::fs::symlink(&victim, dir.join(file_name())).unwrap();
        let path = write_copy(&dir).unwrap();
        assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
        assert_eq!(std::fs::read(&path).unwrap(), HTML);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
