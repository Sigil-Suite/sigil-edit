// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The recovery file of pending edits (requirement 9.7), on the desktop.
//!
//! The pending commands, as [`sigiledit_model::recovery`] records them, are
//! autosaved to one file in the user's local app-data folder (see
//! [`data_dir`]) a few seconds after each change, and the file is deleted
//! as soon as nothing is pending: on save, on discard, and when every edit
//! is undone. So it exists only after a crash, when the next launch offers
//! the edits back in the *Recover unsaved edits* dialog.
//!
//! It holds patient data, so only the user can read it: on macOS and Linux
//! the folder is created `0700` and the file `0600`; on Windows it lives
//! under `%LOCALAPPDATA%`, which is the user's own and does not roam. It
//! holds the commands and the paths of their files, never a copy of a
//! DICOM file, and it is the one file the app writes outside a save besides
//! its settings. Nothing in it goes over the network. The web build has no
//! app-data folder and keeps no recovery file.
//!
//! One running copy of SigilEdit owns the file at a time: the copy that
//! [claims](RecoveryStore::claim) it holds an exclusive lock on an empty
//! lock file beside it for as long as it runs. A copy started while
//! another holds the lock neither offers nor autosaves, so it cannot offer
//! the other's live edits as a crash's, overwrite them, or delete them.
//! The operating system releases the lock when its holder ends, a crash
//! included.
//!
//! The save journal (9.6; [`sigiledit_save::journal`]) sits beside the
//! recovery file, as [`JOURNAL_NAME`], with the same permissions, and only
//! the copy that holds the claim keeps one. It exists only while a save
//! runs; one left at launch is an interrupted save, which the session
//! finishes or rolls back before it offers the recovery file, and reports
//! with [`interrupted_save_message`]. The web build keeps no journal.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{RecoveryError, RecoveryRecord, RestoreReport};
use sigiledit_save::{Recovered, RecoveryOutcome};

use crate::settings::APP_FOLDER;

/// The recovery file's name.
pub const FILE_NAME: &str = "recovery.json";

/// The save journal's name, beside the recovery file.
pub const JOURNAL_NAME: &str = "save-journal.json";

/// The *Interrupted save* dialog's title.
pub const INTERRUPTED_SAVE_TITLE: &str = "Interrupted save";

/// The suffix of the lock file beside the recovery file: `recovery.json.lock`.
const LOCK_SUFFIX: &str = ".lock";

/// The per-user local app-data folder on the operating system `os` (as in
/// [`std::env::consts::OS`]), read from the environment through `var`:
///
/// - Windows: `%LOCALAPPDATA%`, which stays on this machine, rather than
///   the roaming `%APPDATA%` the settings use;
/// - macOS: `$HOME/Library/Application Support`;
/// - elsewhere: `$XDG_DATA_HOME`, or else `$HOME/.local/share`.
///
/// `None` when the variables it needs are not set or are empty.
pub fn data_dir(os: &str, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    match os {
        "windows" => var("LOCALAPPDATA"),
        "macos" => var("HOME").map(|home| home.join("Library").join("Application Support")),
        _ => var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|home| home.join(".local").join("share"))),
    }
}

/// A recovery file as read at launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    /// The pending commands it holds.
    pub record: RecoveryRecord,
    /// When it was last written: at most a few seconds after the last
    /// change before SigilEdit closed.
    pub modified: SystemTime,
}

/// Why the recovery file could not be read.
#[derive(Debug)]
pub enum RecoveryLoadError {
    /// It could not be read from disk.
    Io(io::Error),
    /// It was read, but is not a record this build can use.
    Record(RecoveryError),
}

impl fmt::Display for RecoveryLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecoveryLoadError::Io(error) => write!(f, "The file could not be read: {error}."),
            RecoveryLoadError::Record(error) => write!(f, "It could not be used: {error}."),
        }
    }
}

impl std::error::Error for RecoveryLoadError {}

/// This running copy's claim on a recovery file: an exclusive lock on the
/// lock file beside it, released when this is dropped or the process ends.
#[derive(Debug)]
pub struct RecoveryClaim {
    _lock: fs::File,
}

/// Where the recovery file is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryStore {
    path: PathBuf,
}

impl RecoveryStore {
    /// A store for the recovery file at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The store at `<local app-data folder>/SigilEdit/recovery.json`, or
    /// `None` in the web build and when this machine has no such folder;
    /// pending edits are then not autosaved.
    pub fn default_location() -> Option<Self> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        data_dir(std::env::consts::OS, |name| std::env::var_os(name))
            .map(|dir| Self::new(dir.join(APP_FOLDER).join(FILE_NAME)))
    }

    /// The recovery file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The lock file beside the recovery file, which the copy of SigilEdit
    /// that owns the recovery file holds locked. It is left in place, empty.
    pub fn lock_path(&self) -> PathBuf {
        let mut name = self
            .path
            .file_name()
            .map(OsString::from)
            .unwrap_or_else(|| OsString::from(FILE_NAME));
        name.push(LOCK_SUFFIX);
        self.path.with_file_name(name)
    }

    /// The folder the recovery file is in: the app's data folder, where
    /// the change log of every save is kept too (9.5).
    pub fn data_dir(&self) -> PathBuf {
        self.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    /// The save journal beside the recovery file.
    pub fn journal_path(&self) -> PathBuf {
        self.path.with_file_name(JOURNAL_NAME)
    }

    /// Moves a save journal still there, as one kept because launch
    /// recovery could not finish or roll back its save, out of the next
    /// save's way: renamed beside it for the time `now`, as
    /// `save-journal-1796000000.json`, which no later launch reads. The
    /// new name, or `None` when there was no journal.
    pub fn set_journal_aside(&self, now: SystemTime) -> io::Result<Option<PathBuf>> {
        let journal = self.journal_path();
        if fs::symlink_metadata(&journal).is_err() {
            return Ok(None);
        }
        let secs = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or_default();
        let stem = JOURNAL_NAME.trim_end_matches(".json");
        let aside = (1..)
            .map(|n| match n {
                1 => self.path.with_file_name(format!("{stem}-{secs}.json")),
                n => self.path.with_file_name(format!("{stem}-{secs}-{n}.json")),
            })
            .find(|path| fs::symlink_metadata(path).is_err())
            .unwrap_or_default();
        fs::rename(&journal, &aside)?;
        Ok(Some(aside))
    }

    /// Claims the recovery file for this running copy: locks the lock file
    /// beside it, creating the folder and the file if needed. `Ok(None)`
    /// when another running copy holds it; that copy's edits are then
    /// neither offered nor touched.
    pub fn claim(&self) -> io::Result<Option<RecoveryClaim>> {
        let lock_path = self.lock_path();
        if let Some(folder) = lock_path.parent() {
            create_private_dir(folder)?;
        }
        let lock = open_private_file(&lock_path, false)?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(RecoveryClaim { _lock: lock })),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }

    /// Writes `json`, creating the folder if needed, readable only by the
    /// user. It is written to a temporary file beside it and then renamed
    /// over it, so a failed write never leaves a half-written file.
    pub fn save(&self, json: &str) -> io::Result<()> {
        let folder = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("the recovery path has no folder"))?;
        create_private_dir(folder)?;
        let mut temp_name = self
            .path
            .file_name()
            .map(OsString::from)
            .unwrap_or_else(|| OsString::from(FILE_NAME));
        temp_name.push(".tmp");
        let temp = folder.join(temp_name);
        let written = (|| {
            let mut file = create_private_file(&temp)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()
            // The handle is dropped here, before the rename: Windows cannot
            // rename an open file.
        })();
        written
            .and_then(|()| fs::rename(&temp, &self.path))
            .inspect_err(|_| {
                let _ = fs::remove_file(&temp);
            })
    }

    /// The recovery file, when there is one: `Ok(None)` when there is not.
    pub fn load(&self) -> Result<Option<Stored>, RecoveryLoadError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(RecoveryLoadError::Io(error)),
        };
        let record = RecoveryRecord::from_json(&text).map_err(RecoveryLoadError::Record)?;
        let modified = fs::metadata(&self.path)
            .and_then(|metadata| metadata.modified())
            .map_err(RecoveryLoadError::Io)?;
        Ok(Some(Stored { record, modified }))
    }

    /// Deletes the recovery file, if there is one. A failure is reported
    /// on stderr.
    pub fn remove(&self) {
        match fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => eprintln!(
                "SigilEdit could not delete its recovery file {}: {error}",
                self.path.display()
            ),
        }
    }
}

/// Creates `folder` and its parents; on unix, the folders it creates are
/// `0700`, the user's alone. The saved replacement values of
/// [`crate::deid_values`] use it too.
pub(crate) fn create_private_dir(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder)
}

/// Creates or empties the file at `path` to write; on unix, `0600`, even
/// when it was there before with another mode.
pub(crate) fn create_private_file(path: &Path) -> io::Result<fs::File> {
    open_private_file(path, true)
}

/// Opens the file at `path` to write, creating it, and emptying it when
/// `truncate`; on unix, `0600`, even when it was there before with another
/// mode.
fn open_private_file(path: &Path, truncate: bool) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(truncate);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
    #[cfg(not(unix))]
    options.open(path)
}

/// The *Recover unsaved edits* message: *SigilEdit closed unexpectedly at
/// 14:22. 3 unsaved edits on 1 patient can be restored. Your files were not
/// changed.* `time` is the time as [`time_text`] gives it; without one, the
/// time is left out, and with no patient, the patients are.
pub fn recovery_message(time: &str, edits: usize, patients: usize) -> String {
    let closed = if time.is_empty() {
        "SigilEdit closed unexpectedly.".to_owned()
    } else {
        format!("SigilEdit closed unexpectedly at {time}.")
    };
    let on = if patients == 0 {
        String::new()
    } else {
        format!(" on {}", count_text(patients, "patient", "patients"))
    };
    format!(
        "{closed} {}{on} can be restored. Your files were not changed.",
        count_text(edits, "unsaved edit", "unsaved edits")
    )
}

/// The *Interrupted save* dialog (9.6): its title and its text, for the
/// save `outcome` tells of, which started at `time` as [`time_text`] gives
/// it: *SigilEdit closed at 14:22 while saving 20 files. The save was
/// finished: every file holds the saved edits.* Without a time, it is left
/// out.
pub fn interrupted_save_message(outcome: &RecoveryOutcome, time: &str) -> (String, String) {
    let at = if time.is_empty() {
        String::new()
    } else {
        format!(" at {time}")
    };
    let saving = format!(
        "SigilEdit closed{at} while saving {}",
        count_text(outcome.files, "file", "files")
    );
    let folder = outcome
        .backup_folder
        .as_deref()
        .map(sigiledit_model::workspace::display_path);
    let kept = match &folder {
        Some(folder) => format!("The journal and the backups in {folder} are kept."),
        None => "The journal and the backups are kept.".to_owned(),
    };
    let text = match &outcome.recovered {
        Recovered::Finished { .. } => {
            format!("{saving}. The save was finished: every file holds the saved edits.")
        }
        Recovered::RolledBack => format!(
            "{saving}. The save was rolled back from the backups: every file is as it was before."
        ),
        Recovered::CleanedUp => {
            format!("{saving}, before any file was replaced. No file was changed.")
        }
        Recovered::Unrecoverable { missing, reason } => {
            let why = if missing.is_empty() {
                reason.clone().unwrap_or_default()
            } else {
                let names: Vec<String> = missing
                    .iter()
                    .map(|path| sigiledit_model::workspace::display_path(path))
                    .collect();
                format!(
                    "these files are missing or incomplete: {}",
                    names.join(", ")
                )
            };
            format!(
                "{saving}. The save could not be finished or rolled back, because {why}. {kept}"
            )
        }
        Recovered::Unreadable(reason) => format!(
            "SigilEdit found the journal of a save that did not finish, but could not read it: {reason}. SigilEdit did not change any file; some files may hold the saved edits and others not. The journal is kept."
        ),
    };
    (INTERRUPTED_SAVE_TITLE.to_owned(), text)
}

/// `time` as the dialog shows it: hours and minutes in local time, such as
/// *14:22*. Empty in the web build, which keeps no recovery file.
pub fn time_text(time: SystemTime) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        chrono::DateTime::<chrono::Local>::from(time)
            .format("%H:%M")
            .to_string()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = time;
        String::new()
    }
}

/// What a restore could not put back: how many edits were restored, then
/// one line per edit that was not, with why.
pub fn not_restored_text(report: &RestoreReport) -> String {
    let total = report.restored + report.not_restored.len();
    let mut text = format!(
        "{} of {} restored. These were not, and are not pending:",
        sigiledit_model::text::group_thousands(report.restored),
        count_text(total, "unsaved edit", "unsaved edits"),
    );
    for missed in &report.not_restored {
        text.push_str(&format!("\n{}: {}", missed.line, missed.reason));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::{NotRestored, NotRestoredReason};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A new, empty folder for one test, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "sigiledit-recovery-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("the test folder is created");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    // @req-9.7: the file goes in the user's local app-data folder, which on
    // Windows does not roam.
    #[test]
    fn the_data_folder_is_the_platforms_local_one() {
        let vars = [
            ("APPDATA", r"C:\Users\u\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
            ("HOME", "/home/u"),
        ];
        assert_eq!(
            data_dir("windows", env(&vars)),
            Some(PathBuf::from(r"C:\Users\u\AppData\Local"))
        );
        assert_eq!(
            data_dir("macos", env(&vars)),
            Some(
                PathBuf::from("/home/u")
                    .join("Library")
                    .join("Application Support")
            )
        );
        assert_eq!(
            data_dir("linux", env(&vars)),
            Some(PathBuf::from("/home/u").join(".local").join("share"))
        );
        assert_eq!(
            data_dir(
                "linux",
                env(&[("XDG_DATA_HOME", "/data"), ("HOME", "/home/u")])
            ),
            Some(PathBuf::from("/data"))
        );
        assert_eq!(data_dir("windows", env(&[("APPDATA", "x")])), None);
        assert_eq!(data_dir("macos", env(&[])), None);
        assert_eq!(data_dir("linux", env(&[("HOME", "")])), None);
    }

    fn record() -> RecoveryRecord {
        RecoveryRecord::from_json(r#"{"version":1,"files":[],"commands":[]}"#).unwrap()
    }

    #[test]
    fn a_saved_file_loads_back_and_is_removed() {
        let dir = TempDir::new();
        let store = RecoveryStore::new(dir.0.join(APP_FOLDER).join(FILE_NAME));
        assert!(store.load().unwrap().is_none());
        store.remove();

        let json = record().to_json().unwrap();
        store.save(&json).unwrap();
        let stored = store.load().unwrap().expect("a recovery file");
        assert_eq!(stored.record, record());
        assert!(stored.modified <= SystemTime::now());
        assert!(!dir.0.join(APP_FOLDER).join("recovery.json.tmp").exists());
        // Written again over the first.
        store.save(&json).unwrap();
        assert!(store.load().unwrap().is_some());

        store.remove();
        assert!(!store.path().exists());
        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn a_file_that_cannot_be_used_is_an_error() {
        let dir = TempDir::new();
        let store = RecoveryStore::new(dir.0.join(FILE_NAME));
        fs::write(store.path(), "{ not json").unwrap();
        let error = store.load().unwrap_err();
        assert!(matches!(error, RecoveryLoadError::Record(_)));
        assert!(error.to_string().starts_with("It could not be used: "));
        // A folder in its place cannot be read as a file.
        fs::remove_file(store.path()).unwrap();
        fs::create_dir(store.path()).unwrap();
        assert!(matches!(store.load(), Err(RecoveryLoadError::Io(_))));
    }

    // @req-9.7: one running copy owns the recovery file at a time, and
    // gives it up when it ends.
    #[test]
    fn one_running_copy_claims_the_file_at_a_time() {
        let dir = TempDir::new();
        let store = RecoveryStore::new(dir.0.join(APP_FOLDER).join(FILE_NAME));
        assert_eq!(
            store.lock_path(),
            dir.0.join(APP_FOLDER).join("recovery.json.lock")
        );
        {
            // The first copy's claim lasts until the end of this block.
            let _first = store.claim().unwrap().expect("the first copy claims it");
            assert!(store.lock_path().exists());
            assert!(store.claim().unwrap().is_none(), "a second copy does not");
        }
        assert!(store.claim().unwrap().is_some(), "free once the first ends");
    }

    // @req-9.7: only the user can read the file.
    #[cfg(unix)]
    #[test]
    fn the_file_and_its_folder_are_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let folder = dir.0.join(APP_FOLDER);
        let store = RecoveryStore::new(folder.join(FILE_NAME));
        store.save("{}").unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(store.path()) & 0o077, 0);
        assert_eq!(mode(store.path()), 0o600);
        assert_eq!(mode(&folder), 0o700);

        // A file left readable by others is made private when written.
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o644)).unwrap();
        let temp = folder.join("recovery.json.tmp");
        fs::write(&temp, "").unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o644)).unwrap();
        store.save("{}").unwrap();
        assert_eq!(mode(store.path()), 0o600);
    }

    // @req-9.7: the message as the design page has it, with live counts.
    #[test]
    fn the_message_names_the_time_and_counts() {
        assert_eq!(
            recovery_message("14:22", 3, 1),
            "SigilEdit closed unexpectedly at 14:22. 3 unsaved edits on 1 patient can be \
             restored. Your files were not changed."
        );
        assert_eq!(
            recovery_message("09:05", 1, 2),
            "SigilEdit closed unexpectedly at 09:05. 1 unsaved edit on 2 patients can be \
             restored. Your files were not changed."
        );
        assert_eq!(
            recovery_message("", 1_200, 0),
            "SigilEdit closed unexpectedly. 1,200 unsaved edits can be restored. Your files \
             were not changed."
        );
    }

    #[test]
    fn the_journal_is_beside_the_recovery_file() {
        let folder = PathBuf::from("data").join(APP_FOLDER);
        let store = RecoveryStore::new(folder.join(FILE_NAME));
        assert_eq!(store.journal_path(), folder.join("save-journal.json"));
        assert_eq!(store.data_dir(), folder);
    }

    #[test]
    fn a_journal_still_there_is_set_aside_and_never_overwritten() {
        let folder =
            std::env::temp_dir().join(format!("sigiledit-journal-aside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let store = RecoveryStore::new(folder.join(FILE_NAME));
        let now = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_796_000_000);
        assert_eq!(store.set_journal_aside(now).unwrap(), None);

        fs::write(store.journal_path(), b"first").unwrap();
        let first = store.set_journal_aside(now).unwrap();
        assert_eq!(first, Some(folder.join("save-journal-1796000000.json")));
        fs::write(store.journal_path(), b"second").unwrap();
        let second = store.set_journal_aside(now).unwrap();
        assert_eq!(second, Some(folder.join("save-journal-1796000000-2.json")));
        assert!(!store.journal_path().exists());
        assert_eq!(fs::read(first.unwrap()).unwrap(), b"first");
        assert_eq!(fs::read(second.unwrap()).unwrap(), b"second");
        fs::remove_dir_all(&folder).unwrap();
    }

    fn outcome(recovered: Recovered) -> RecoveryOutcome {
        RecoveryOutcome {
            recovered,
            files: 20,
            started: Some(SystemTime::UNIX_EPOCH),
            backup_folder: Some(PathBuf::from("p").join(".sigiledit-backups")),
        }
    }

    // @req-9.6: the next launch says what became of the interrupted save.
    #[test]
    fn the_interrupted_save_message_says_what_was_done() {
        let text = |recovered: Recovered, time: &str| {
            let (title, text) = interrupted_save_message(&outcome(recovered), time);
            assert_eq!(title, "Interrupted save");
            text
        };
        assert_eq!(
            text(Recovered::Finished { silent: false }, "14:22"),
            "SigilEdit closed at 14:22 while saving 20 files. The save was finished: every file \
             holds the saved edits."
        );
        assert_eq!(
            text(Recovered::RolledBack, "14:22"),
            "SigilEdit closed at 14:22 while saving 20 files. The save was rolled back from the \
             backups: every file is as it was before."
        );
        assert_eq!(
            text(Recovered::CleanedUp, ""),
            "SigilEdit closed while saving 20 files, before any file was replaced. No file was \
             changed."
        );
        let missing = vec![
            PathBuf::from("p").join(".ct-020.dcm.sigiledit-tmp"),
            PathBuf::from("p")
                .join(".sigiledit-backups")
                .join("ct-001.dcm"),
        ];
        assert_eq!(
            text(
                Recovered::Unrecoverable {
                    missing: missing.clone(),
                    reason: None
                },
                "14:22"
            ),
            format!(
                "SigilEdit closed at 14:22 while saving 20 files. The save could not be finished \
                 or rolled back, because these files are missing or incomplete: {}, {}. The \
                 journal and the backups in {} are kept.",
                missing[0].display(),
                missing[1].display(),
                PathBuf::from("p").join(".sigiledit-backups").display()
            )
        );
        assert_eq!(
            text(
                Recovered::Unrecoverable {
                    missing: Vec::new(),
                    reason: Some("ct-001.dcm could not be swapped in: denied".to_owned())
                },
                "14:22"
            ),
            format!(
                "SigilEdit closed at 14:22 while saving 20 files. The save could not be finished \
                 or rolled back, because ct-001.dcm could not be swapped in: denied. The journal \
                 and the backups in {} are kept.",
                PathBuf::from("p").join(".sigiledit-backups").display()
            )
        );
        assert_eq!(
            text(
                Recovered::Unreadable("it is not a save journal".to_owned()),
                ""
            ),
            "SigilEdit found the journal of a save that did not finish, but could not read it: \
             it is not a save journal. SigilEdit did not change any file; some files may hold the saved edits and others not. The journal is kept."
        );
    }

    #[test]
    fn the_time_is_hours_and_minutes() {
        let text = time_text(SystemTime::now());
        assert_eq!(text.len(), 5, "{text}");
        assert_eq!(&text[2..3], ":");
        assert!(
            text.chars()
                .filter(|c| *c != ':')
                .all(|c| c.is_ascii_digit())
        );
    }

    #[test]
    fn what_was_not_restored_is_listed_with_why() {
        let report = RestoreReport {
            restored: 3,
            not_restored: vec![
                NotRestored {
                    line: "Set Patient's Name · CT".to_owned(),
                    reason: NotRestoredReason::Missing("ct-001.dcm".to_owned()),
                },
                NotRestored {
                    line: "Delete Study ID · CT".to_owned(),
                    reason: NotRestoredReason::NoLongerMatches,
                },
            ],
        };
        assert_eq!(
            not_restored_text(&report),
            "3 of 5 unsaved edits restored. These were not, and are not pending:\n\
             Set Patient's Name · CT: ct-001.dcm was not found\n\
             Delete Study ID · CT: the file no longer matches"
        );
    }
}
