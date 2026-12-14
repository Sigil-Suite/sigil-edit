// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Opening the tag info card's links to the DICOM Standard (requirement
//! 3.8) in the system browser, and a file's folder in the system file
//! manager (the patient tree's *Show in folder*, story 1044).
//!
//! A link opens only when the user clicks it, and only a link of the card
//! on screen ([`crate::session`] checks). SigilEdit itself makes no network
//! request: the browser loads the page, as for any link the user follows.
//! The web build has no system browser to hand a link to, so the card shows
//! no links there ([`CAN_OPEN_LINKS`]); nor has it a file manager, so the
//! tree offers no *Show in folder* there ([`CAN_SHOW_IN_FOLDER`]).

use std::path::{Path, PathBuf};

use sigiledit_model::Location;

/// Opens what the user clicked in the system's own apps.
pub trait LinkOpener {
    /// Opens `url`.
    fn open(&self, url: &str);
    /// Shows `file` in the system file manager: its folder, the file
    /// picked out where the file manager can.
    fn show_in_folder(&self, file: &Path);
}

/// Whether this build can open links: the desktop builds can, the web
/// build cannot.
pub const CAN_OPEN_LINKS: bool = cfg!(not(target_arch = "wasm32"));

/// Whether this build offers *Show in folder*: the desktop builds do, the
/// web build does not.
pub const CAN_SHOW_IN_FOLDER: bool = cfg!(not(target_arch = "wasm32"));

/// The file on disk that *Show in folder* shows for a file opened from
/// `location`: the file itself, or for a zip entry, its archive.
pub fn on_disk(location: &Location) -> PathBuf {
    match location {
        Location::Disk(path) => path.clone(),
        Location::ZipEntry { archive, .. } => archive.clone(),
    }
}

/// The systems *Show in folder* knows the file manager of.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileManager {
    /// Explorer, which picks the file out: `explorer /select,‹file›`.
    Windows,
    /// Finder, which picks the file out: `open -R ‹file›`.
    MacOs,
    /// The desktop's own, opened on the folder: `xdg-open ‹folder›`.
    Linux,
}

#[cfg(not(target_arch = "wasm32"))]
impl FileManager {
    /// The file manager of the system this build runs on.
    pub fn this_system() -> Self {
        if cfg!(windows) {
            FileManager::Windows
        } else if cfg!(target_os = "macos") {
            FileManager::MacOs
        } else {
            FileManager::Linux
        }
    }

    /// The program and arguments that show `file`. A canonical Windows
    /// path's `\\?\` prefix, which Explorer does not take, is dropped.
    pub fn command_line(self, file: &Path) -> (&'static str, Vec<std::ffi::OsString>) {
        let shown = PathBuf::from(sigiledit_model::workspace::display_path(file));
        match self {
            FileManager::Windows => {
                let mut select = std::ffi::OsString::from("/select,");
                select.push(shown.as_os_str());
                ("explorer", vec![select])
            }
            FileManager::MacOs => ("open", vec!["-R".into(), shown.into_os_string()]),
            FileManager::Linux => {
                let folder = shown.parent().map_or(shown.clone(), Path::to_path_buf);
                ("xdg-open", vec![folder.into_os_string()])
            }
        }
    }
}

/// The system browser, on the desktop.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemBrowser;

#[cfg(not(target_arch = "wasm32"))]
impl LinkOpener for SystemBrowser {
    fn open(&self, url: &str) {
        // Nothing to tell the user if no browser starts: the card stays as
        // it was.
        let _ = open::that_detached(url);
    }

    fn show_in_folder(&self, file: &Path) {
        let (program, args) = FileManager::this_system().command_line(file);
        // Nothing to tell the user if no file manager starts.
        let _ = start_reaped(std::process::Command::new(program).args(args));
    }
}

/// What [`start_reaped`] gives: the thread that waits for the program, which
/// ends with its exit status.
#[cfg(not(target_arch = "wasm32"))]
type Reaper = std::thread::JoinHandle<std::io::Result<std::process::ExitStatus>>;

/// Starts `command` and waits for it on a thread of its own, so the call
/// returns at once and the program is reaped when it ends: on macOS and
/// Linux a child that is never waited for stays a zombie for as long as the
/// app runs, one for each *Show in folder*. Nothing has to join the thread.
#[cfg(not(target_arch = "wasm32"))]
fn start_reaped(command: &mut std::process::Command) -> std::io::Result<Reaper> {
    let mut child = command.spawn()?;
    Ok(std::thread::spawn(move || child.wait()))
}

/// Opens nothing: where there is no system browser, and for tests that
/// click no links.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoLinks;

impl LinkOpener for NoLinks {
    fn open(&self, _url: &str) {}
    fn show_in_folder(&self, _file: &Path) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_build_opens_links() {
        assert_eq!(CAN_OPEN_LINKS, !cfg!(target_arch = "wasm32"));
        NoLinks.open("https://example.invalid/");
    }

    // Story 1044: Show in folder is offered on the desktop only, and shows
    // a disk file itself, or a zip entry's archive.
    #[test]
    fn show_in_folder_shows_the_file_or_its_archive() {
        assert_eq!(CAN_SHOW_IN_FOLDER, !cfg!(target_arch = "wasm32"));
        let file = Path::new("patients").join("ct").join("ct-001.dcm");
        assert_eq!(on_disk(&Location::Disk(file.clone())), file);
        let archive = Path::new("patients").join("export.zip");
        assert_eq!(
            on_disk(&Location::ZipEntry {
                archive: archive.clone(),
                entry: "ct/ct-001.dcm".to_owned(),
            }),
            archive
        );
        NoLinks.show_in_folder(&file);
    }

    // Story 1044: each system's file manager is started on the file, or on
    // its folder where it cannot pick the file out.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn each_file_manager_gets_its_own_command_line() {
        use std::ffi::OsString;
        let folder = Path::new("patients").join("ct");
        let file = folder.join("ct-001.dcm");
        let mut select = OsString::from("/select,");
        select.push(file.as_os_str());
        assert_eq!(
            FileManager::Windows.command_line(&file),
            ("explorer", vec![select])
        );
        assert_eq!(
            FileManager::MacOs.command_line(&file),
            (
                "open",
                vec![OsString::from("-R"), file.clone().into_os_string()]
            )
        );
        assert_eq!(
            FileManager::Linux.command_line(&file),
            ("xdg-open", vec![folder.into_os_string()])
        );
        // A canonical Windows path is given without its `\\?\` prefix.
        let canonical = PathBuf::from(r"\\?\C:\patients\ct-001.dcm");
        assert_eq!(
            FileManager::Windows.command_line(&canonical).1,
            [OsString::from(r"/select,C:\patients\ct-001.dcm")]
        );
        let expected = if cfg!(windows) {
            FileManager::Windows
        } else if cfg!(target_os = "macos") {
            FileManager::MacOs
        } else {
            FileManager::Linux
        };
        assert_eq!(FileManager::this_system(), expected);
    }

    // Show in folder's program is waited for on a thread of its own, so it
    // is reaped once it ends and leaves no zombie on macOS and Linux: the
    // thread ends with the program's own exit status, which only waiting
    // for it gives. The program is this test binary, given an option it
    // refuses, so it fails at once.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_started_program_is_waited_for() {
        use std::process::{Command, Stdio};
        let mut command = Command::new(std::env::current_exe().expect("the test binary"));
        command
            .arg("--no-such-option")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = start_reaped(&mut command)
            .expect("the program starts")
            .join()
            .expect("the thread ends")
            .expect("the program is waited for");
        assert!(!status.success(), "{status}");
        assert!(status.code().is_some(), "{status}");

        // A program that cannot start gives the error, and no thread.
        let missing = start_reaped(&mut Command::new("sigiledit-no-such-program"));
        assert!(missing.is_err());
    }
}
