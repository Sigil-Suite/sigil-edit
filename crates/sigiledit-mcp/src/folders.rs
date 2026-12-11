// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The agent folders (12.10): the folders an agent may read from, and the
//! output folder it may write to, with the one check every path an agent
//! tool is given passes through before the tool runs.
//!
//! The check resolves the path first: links are followed and `.` and `..`
//! removed by the file system ([`std::fs::canonicalize`]), for the path
//! itself or, for a file not written yet, its nearest folder that exists.
//! The resolved path must then lie inside one of the folders, resolved the
//! same way, compared component by component. So neither `..` nor a link
//! leads out of a folder, and a folder named `in` does not let in `inside`.
//!
//! The folders limit agents only. The user's own opening and saving in the
//! app never call this check.

use std::fmt;
use std::path::{Component, Path, PathBuf};

/// The agent folders and the output folder: see the module documentation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentFolders {
    agent: Vec<PathBuf>,
    output: Option<PathBuf>,
}

/// Why a folder cannot be added, or a path is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderError {
    /// A folder or a path that is not absolute.
    NotAbsolute(PathBuf),
    /// A folder already in the list.
    Duplicate(PathBuf),
    /// There are no agent folders, so every path is refused.
    NoFolders,
    /// The path, resolved, is outside every agent folder.
    Outside(PathBuf),
    /// The path cannot be resolved, with why.
    Unresolvable(PathBuf, String),
}

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAbsolute(path) => write!(f, "{} is not an absolute path.", path.display()),
            Self::Duplicate(path) => write!(f, "{} is already an agent folder.", path.display()),
            Self::NoFolders => f.write_str(
                "No agent folders are set: add one in SigilEdit, Tools › Agent Access (MCP).",
            ),
            Self::Outside(path) => write!(
                f,
                "{} is outside the agent folders, so SigilEdit refuses it.",
                path.display()
            ),
            Self::Unresolvable(path, why) => {
                write!(f, "{} cannot be resolved: {why}", path.display())
            }
        }
    }
}

impl std::error::Error for FolderError {}

impl AgentFolders {
    /// No folders: every path is refused.
    pub fn new() -> Self {
        Self::default()
    }

    /// `agent` folders and the `output` folder, as the settings hold them:
    /// paths that are not absolute, and repeats, are left out.
    pub fn from_parts(agent: impl IntoIterator<Item = PathBuf>, output: Option<PathBuf>) -> Self {
        let mut folders = Self::new();
        for folder in agent {
            let _ = folders.add(folder);
        }
        folders.output = output.filter(|path| path.is_absolute());
        folders
    }

    /// Adds `folder` to the agent folders. Refused when it is not absolute
    /// or is listed already.
    pub fn add(&mut self, folder: PathBuf) -> Result<(), FolderError> {
        if !folder.is_absolute() {
            return Err(FolderError::NotAbsolute(folder));
        }
        if self.agent.contains(&folder) {
            return Err(FolderError::Duplicate(folder));
        }
        self.agent.push(folder);
        Ok(())
    }

    /// Removes `folder` from the agent folders; whether it was there.
    pub fn remove(&mut self, folder: &Path) -> bool {
        let before = self.agent.len();
        self.agent.retain(|listed| listed != folder);
        self.agent.len() != before
    }

    /// The agent folders, in the order they were added.
    pub fn list(&self) -> &[PathBuf] {
        &self.agent
    }

    /// The output folder.
    pub fn output(&self) -> Option<&Path> {
        self.output.as_deref()
    }

    /// Sets the output folder; one that is not absolute is refused.
    pub fn set_output(&mut self, folder: Option<PathBuf>) -> Result<(), FolderError> {
        match folder {
            Some(folder) if !folder.is_absolute() => Err(FolderError::NotAbsolute(folder)),
            folder => {
                self.output = folder;
                Ok(())
            }
        }
    }

    /// Whether there is no folder at all.
    pub fn is_empty(&self) -> bool {
        self.agent.is_empty() && self.output.is_none()
    }

    /// The path an agent tool may use for `path`: `path` resolved, when it
    /// lies inside an agent folder or the output folder; otherwise why it
    /// is refused. A path that does not exist yet, such as a file a tool
    /// will write, is resolved through its nearest folder that does, and
    /// may not hold `..` or a link to nothing below it. A folder that does
    /// not exist lets in nothing.
    pub fn check(&self, path: &Path) -> Result<PathBuf, FolderError> {
        if !path.is_absolute() {
            return Err(FolderError::NotAbsolute(path.to_path_buf()));
        }
        if self.is_empty() {
            return Err(FolderError::NoFolders);
        }
        let resolved = resolve(path)?;
        let inside = self
            .agent
            .iter()
            .chain(self.output.iter())
            .filter_map(|folder| std::fs::canonicalize(folder).ok())
            .any(|folder| resolved.starts_with(folder));
        if inside {
            Ok(resolved)
        } else {
            Err(FolderError::Outside(path.to_path_buf()))
        }
    }
}

/// `path` resolved by the file system; for a path that does not exist, its
/// nearest existing ancestor resolved, with the rest added back, which may
/// hold only plain names.
fn resolve(path: &Path) -> Result<PathBuf, FolderError> {
    let unresolvable =
        |why: &dyn fmt::Display| FolderError::Unresolvable(path.to_path_buf(), why.to_string());
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        let error = match std::fs::canonicalize(existing) {
            Ok(mut resolved) => {
                for name in missing.iter().rev() {
                    resolved.push(name);
                }
                return Ok(resolved);
            }
            Err(error) => error,
        };
        // A part that cannot be resolved but is there is a link to nothing
        // (or to a loop): its name taken off and added back would let a
        // tool that later writes it follow the link out of the folders.
        if std::fs::symlink_metadata(existing).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(unresolvable(&format!(
                "{} is a link whose target does not exist",
                existing.display()
            )));
        }
        // Below the part that exists, only plain names: a `..` there could
        // climb out of the folder once the folders above it are made.
        match (existing.components().next_back(), existing.parent()) {
            (Some(Component::Normal(name)), Some(parent)) => {
                missing.push(name.to_owned());
                existing = parent;
            }
            (Some(Component::ParentDir | Component::CurDir), _) => {
                return Err(unresolvable(
                    &"it holds \"..\" below a folder that does not exist",
                ));
            }
            _ => return Err(unresolvable(&error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A new, empty folder for one test, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "sigiledit-mcp-folders-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("agent-in")).unwrap();
            fs::create_dir_all(path.join("agent-out")).unwrap();
            fs::create_dir_all(path.join("private")).unwrap();
            fs::write(path.join("agent-in").join("ct.dcm"), b"x").unwrap();
            fs::write(path.join("private").join("rtplan.dcm"), b"x").unwrap();
            Self(path)
        }

        fn path(&self, relative: &str) -> PathBuf {
            relative
                .split('/')
                .fold(self.0.clone(), |p, part| p.join(part))
        }

        fn folders(&self) -> AgentFolders {
            AgentFolders::from_parts([self.path("agent-in")], Some(self.path("agent-out")))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // @req-12.10 @unit
    #[test]
    fn folders_are_added_removed_and_listed() {
        let dir = TempDir::new();
        let mut folders = AgentFolders::new();
        assert!(folders.is_empty());
        folders.add(dir.path("agent-in")).unwrap();
        folders.add(dir.path("private")).unwrap();
        assert_eq!(folders.list(), [dir.path("agent-in"), dir.path("private")]);
        assert_eq!(
            folders.add(dir.path("agent-in")),
            Err(FolderError::Duplicate(dir.path("agent-in")))
        );
        let relative = Path::new("agent-in").to_path_buf();
        assert_eq!(
            folders.add(relative.clone()),
            Err(FolderError::NotAbsolute(relative.clone()))
        );
        assert!(folders.remove(&dir.path("private")));
        assert!(!folders.remove(&dir.path("private")));
        assert_eq!(folders.list(), [dir.path("agent-in")]);
        assert_eq!(folders.output(), None);
        folders.set_output(Some(dir.path("agent-out"))).unwrap();
        assert_eq!(folders.output(), Some(dir.path("agent-out").as_path()));
        assert_eq!(
            folders.set_output(Some(relative.clone())),
            Err(FolderError::NotAbsolute(relative.clone()))
        );
        // The settings' lists drop what cannot be a folder.
        let read = AgentFolders::from_parts(
            [dir.path("agent-in"), relative.clone(), dir.path("agent-in")],
            Some(relative),
        );
        assert_eq!(read.list(), [dir.path("agent-in")]);
        assert_eq!(read.output(), None);
    }

    // @req-12.10 @unit
    #[test]
    fn a_path_inside_a_folder_is_allowed() {
        let dir = TempDir::new();
        let folders = dir.folders();
        let checked = folders.check(&dir.path("agent-in/ct.dcm")).unwrap();
        assert_eq!(
            checked,
            fs::canonicalize(dir.path("agent-in/ct.dcm")).unwrap()
        );
        // The folder itself.
        assert!(folders.check(&dir.path("agent-in")).is_ok());
        // `..` that stays inside.
        let inside = dir.path("agent-in").join("sub").join("..").join("ct.dcm");
        fs::create_dir_all(dir.path("agent-in/sub")).unwrap();
        assert_eq!(folders.check(&inside).unwrap(), checked);
    }

    // @req-12.10 @unit
    #[test]
    fn dot_dot_out_of_a_folder_is_refused() {
        let dir = TempDir::new();
        let folders = dir.folders();
        let escape = dir
            .path("agent-in")
            .join("..")
            .join("private")
            .join("rtplan.dcm");
        assert_eq!(
            folders.check(&escape),
            Err(FolderError::Outside(escape.clone()))
        );
        assert!(matches!(
            folders.check(&dir.path("private/rtplan.dcm")),
            Err(FolderError::Outside(_))
        ));
        // A sibling whose name starts with the folder's is not inside it.
        fs::create_dir_all(dir.path("agent-inside")).unwrap();
        assert!(matches!(
            folders.check(&dir.path("agent-inside")),
            Err(FolderError::Outside(_))
        ));
        // `..` below a folder that does not exist yet is refused outright.
        // Windows takes the `..` off as text before it opens a path, so there
        // it resolves to the private folder and is refused as outside.
        let new = dir
            .path("agent-out")
            .join("new")
            .join("..")
            .join("..")
            .join("private")
            .join("x.dcm");
        let refused = folders.check(&new);
        #[cfg(not(windows))]
        assert!(matches!(refused, Err(FolderError::Unresolvable(..))));
        #[cfg(windows)]
        assert!(matches!(refused, Err(FolderError::Outside(_))));
    }

    // @req-12.10 @unit
    #[test]
    fn a_new_file_in_the_output_folder_is_allowed() {
        let dir = TempDir::new();
        let folders = dir.folders();
        let new = dir.path("agent-out").join("Patient").join("ct-copy.dcm");
        let checked = folders.check(&new).unwrap();
        assert_eq!(
            checked,
            fs::canonicalize(dir.path("agent-out"))
                .unwrap()
                .join("Patient")
                .join("ct-copy.dcm")
        );
        assert!(!new.exists(), "the check writes nothing");
        // A new file outside every folder is refused.
        assert!(matches!(
            folders.check(&dir.path("private/new.dcm")),
            Err(FolderError::Outside(_))
        ));
    }

    // @req-12.10 @unit
    #[test]
    fn without_folders_or_with_a_relative_path_everything_is_refused() {
        let dir = TempDir::new();
        assert_eq!(
            AgentFolders::new().check(&dir.path("agent-in/ct.dcm")),
            Err(FolderError::NoFolders)
        );
        let relative = Path::new("agent-in").join("ct.dcm");
        assert_eq!(
            dir.folders().check(&relative),
            Err(FolderError::NotAbsolute(relative))
        );
        // A folder that does not exist lets in nothing.
        let gone = AgentFolders::from_parts([dir.path("gone")], None);
        assert!(gone.check(&dir.path("gone/new.dcm")).is_err());
        assert!(
            FolderError::NoFolders
                .to_string()
                .contains("Tools › Agent Access (MCP)")
        );
    }

    // @req-12.10 @unit: a link inside a folder that points out of it does
    // not let the agent out.
    #[cfg(unix)]
    #[test]
    fn a_link_out_of_a_folder_is_refused() {
        let dir = TempDir::new();
        let folders = dir.folders();
        std::os::unix::fs::symlink(dir.path("private"), dir.path("agent-in/link")).unwrap();
        std::os::unix::fs::symlink(
            dir.path("private/rtplan.dcm"),
            dir.path("agent-in/plan.dcm"),
        )
        .unwrap();
        for path in [
            dir.path("agent-in/link/rtplan.dcm"),
            dir.path("agent-in/plan.dcm"),
            dir.path("agent-in/link/new.dcm"),
        ] {
            assert!(
                matches!(folders.check(&path), Err(FolderError::Outside(_))),
                "{}",
                path.display()
            );
        }
        // A link to a file or folder outside that does not exist yet is
        // refused too, as the file itself and as a folder in the middle of
        // a path, so a tool that writes it cannot follow it out.
        std::os::unix::fs::symlink(
            dir.path("private/not-yet.dcm"),
            dir.path("agent-out/report.dcm"),
        )
        .unwrap();
        std::os::unix::fs::symlink(dir.path("private/not-yet"), dir.path("agent-out/later"))
            .unwrap();
        for path in [
            dir.path("agent-out/report.dcm"),
            dir.path("agent-out/later/new.dcm"),
        ] {
            assert!(
                matches!(folders.check(&path), Err(FolderError::Unresolvable(..))),
                "{}",
                path.display()
            );
        }
        assert!(!dir.path("private/not-yet.dcm").exists());
    }

    // @req-12.10 @unit: Windows' `\\?\` form of a path inside a folder is
    // the same path, and is allowed; its form of a path outside is refused.
    #[cfg(windows)]
    #[test]
    fn a_verbatim_windows_path_inside_a_folder_is_allowed() {
        let dir = TempDir::new();
        let folders = dir.folders();
        let verbatim = fs::canonicalize(dir.path("agent-in/ct.dcm")).unwrap();
        assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(folders.check(&verbatim).unwrap(), verbatim);
        let outside = fs::canonicalize(dir.path("private/rtplan.dcm")).unwrap();
        assert!(matches!(
            folders.check(&outside),
            Err(FolderError::Outside(_))
        ));
        // Folders given in the `\\?\` form work the same.
        let verbatim_folders =
            AgentFolders::from_parts([fs::canonicalize(dir.path("agent-in")).unwrap()], None);
        assert!(verbatim_folders.check(&dir.path("agent-in/ct.dcm")).is_ok());
    }
}
