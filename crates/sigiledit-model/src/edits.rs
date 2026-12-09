// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where the *edited* state of an element comes from.
//!
//! Find in all files (requirement 3.7) filters and marks matches whose
//! element has a pending edit, and Compare files (3.6) compares a file as
//! it is on disk with the file as its pending edits leave it. Both ask an
//! [`EditSource`], and never look at pending changes themselves. The app's
//! source is the [`Workspace`], whose pending commands
//! ([`crate::commands`]) say which elements are edited, and which keeps
//! each changed file as it was opened. [`NoEdits`] has no edits at all.

use sigiledit_dicom::DicomFile;

use crate::tags::NodePath;
use crate::workspace::{FileId, Workspace};

/// Says which elements have a pending edit.
pub trait EditSource {
    /// Whether the element or item at `path` of the open file `file` has a
    /// pending edit.
    fn is_edited(&self, file: FileId, path: &NodePath) -> bool;

    /// The open file `file` as it is on disk, before its pending edits: the
    /// model the before-and-after comparison reads as its first side.
    /// `None` when the file has no pending edit, which is the default.
    fn original_file(&self, _file: FileId) -> Option<&DicomFile> {
        None
    }
}

/// No pending edits anywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoEdits;

impl EditSource for NoEdits {
    fn is_edited(&self, _file: FileId, _path: &NodePath) -> bool {
        false
    }
}

/// The workspace's pending commands: an element is edited when a pending
/// command changed it. An item is never edited itself, nor is an element an
/// edit cannot address (see [`NodePath::element_path`]).
impl EditSource for Workspace {
    fn is_edited(&self, file: FileId, path: &NodePath) -> bool {
        let Some(open) = self.get(file) else {
            return false;
        };
        path.element_path(&open.file)
            .is_some_and(|path| self.is_pending(file, &path))
    }

    fn original_file(&self, file: FileId) -> Option<&DicomFile> {
        if !self.pending_files().contains(&file) {
            return None;
        }
        self.original(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandKind, Edit, Source};
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::Part;
    use crate::tags::path::tests::file;
    use crate::workspace::Location;
    use sigiledit_dicom::{ElementPath, PathStep};

    #[test]
    fn no_edits_has_no_edited_element() {
        let path = NodePath::top(Part::Body, 0, 0x0010_0010);
        assert!(!NoEdits.is_edited(FileId(0), &path));
        assert!(!NoEdits.is_edited(FileId(7), &path.item_at(0).unwrap()));
    }

    #[test]
    fn no_edits_has_no_original_file() {
        assert!(NoEdits.original_file(FileId(0)).is_none());
        assert!(NoEdits.original_file(FileId(7)).is_none());
    }

    fn workspace() -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: vec![Loaded {
                location: Location::Disk("/p/a.dcm".into()),
                file: file(),
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    #[test]
    fn the_workspace_says_what_its_pending_commands_edited() {
        let mut workspace = workspace();
        let id = FileId(0);
        let name = NodePath::top(Part::Body, 1, 0x0010_0010);
        let repeated = NodePath::top(Part::Body, 2, 0x0010_0010);
        let beams = NodePath::top(Part::Body, 3, 0x300A_00B0);
        let angle = beams
            .item_at(0)
            .unwrap()
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_011E)
            .unwrap();
        let edited = |workspace: &Workspace| {
            [&name, &repeated, &beams, &angle, &angle.parent().unwrap()]
                .map(|path| workspace.is_edited(id, path))
        };
        // Before any command.
        assert_eq!(edited(&workspace), [false; 5]);
        assert!(workspace.original_file(id).is_none());

        let steps = vec![
            PathStep {
                sequence: 0x300A_00B0,
                item: 0,
            },
            PathStep {
                sequence: 0x300A_0111,
                item: 0,
            },
        ];
        workspace
            .apply(
                CommandKind::SetValue,
                vec![
                    Edit::set_value(id, ElementPath::top(0x0010_0010), "X^Y"),
                    Edit::set_value(id, ElementPath::nested(steps, 0x300A_011E), "190"),
                ],
                Source::User,
            )
            .unwrap();
        // The edited elements only: not the second Patient's Name, nor the
        // sequence or item above the angle.
        assert_eq!(edited(&workspace), [true, false, false, true, false]);
        assert_eq!(workspace.original_file(id), Some(&file()));
        assert!(!workspace.is_edited(FileId(9), &name));
        assert!(workspace.original_file(FileId(9)).is_none());

        workspace.undo().unwrap();
        assert_eq!(edited(&workspace), [false; 5]);
        assert!(workspace.original_file(id).is_none());

        workspace.redo().unwrap();
        assert!(workspace.is_edited(id, &name));
        workspace.discard();
        assert_eq!(edited(&workspace), [false; 5]);
        assert!(workspace.original_file(id).is_none());
    }
}
