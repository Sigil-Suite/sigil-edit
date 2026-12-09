// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The per-save UID choice (requirement 6.2): *Keep existing UIDs*, the
//! default, or *New SOP Instance UIDs for edited files, references in
//! loaded files updated*.
//!
//! The choice is a [`SaveOptions`] field, so the plan, its dry run and
//! change log, and the files [`crate::execute()`] writes all follow it.
//! With new UIDs, the save works from a [prepared](prepare) copy of the
//! workspace that has one more command, never staged: SE-54's
//! [`Workspace::regenerate_uids_with`] of SOP Instance UIDs alone, for the
//! edited files. So:
//!
//! - **Edited files** are those with a pending change, DICOMDIRs left out.
//!   Each gets a new SOP Instance UID; every other file keeps its own. A
//!   file whose own SOP Instance UID the user already changed keeps that
//!   value.
//! - **References** to each old UID in the loaded files are pointed at the
//!   new one through SE-53's scan and rewrite: a file changed only by such
//!   a reference is written too, keeping its own UID. Study, Series, Frame
//!   of Reference and SOP Class UIDs are never changed.
//! - **Media Storage SOP Instance UID** (0002,0003) follows each new UID on
//!   its own line, through [`Workspace::apply`] (6.5).
//! - **The 6.5 rules.** References in files that are not loaded are not
//!   updated, and a reference to a SOP Instance UID several loaded files
//!   share is left unchanged: [`uid_notes`] says both, as every place that
//!   updates references does. The save has no picker.
//! - **The same UIDs every time.** The new UIDs come from
//!   [`SaveOptions::uid_seed`], so a plan worked out again, and the save that
//!   writes it, give each file the same new UID the dry run showed.
//!
//! The workspace passed in is only read: nothing changes in the loaded data
//! until the save is written, and then only as a save in place reloads it.

use std::borrow::Cow;

use sigiledit_dicom::ElementPath;
use sigiledit_model::open::is_dicomdir;
use sigiledit_model::{
    DuplicatePicks, FileId, JoinedUids, Source, TargetKind, UNLOADED_FILES_NOTE, UidKinds,
    Workspace, scan_references,
};

use crate::plan::SaveOptions;

/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;

/// What the save does to UIDs (6.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UidChoice {
    /// *Keep existing UIDs (default)*: every file is written with its UIDs
    /// and references as loaded, pending edits included.
    #[default]
    Keep,
    /// *New SOP Instance UIDs for edited files, references in loaded files
    /// updated*.
    NewSop,
}

/// The files that get a new SOP Instance UID with
/// [`UidChoice::NewSop`]: every file with a pending change, in load
/// order, but a DICOMDIR and a file whose own SOP Instance UID a pending
/// edit already sets.
pub fn new_uid_files(workspace: &Workspace) -> Vec<FileId> {
    let pending = workspace.pending_files();
    let own = ElementPath::top(SOP_INSTANCE_UID);
    workspace
        .files()
        .iter()
        .filter(|open| pending.contains(&open.id))
        .filter(|open| !is_dicomdir(&open.file))
        .filter(|open| !workspace.is_pending(open.id, &own))
        .map(|open| open.id)
        .collect()
}

/// The numbers the new UIDs are made from: a counter from `seed`, so the
/// same seed always gives the same UIDs.
fn numbers(seed: u128) -> impl FnMut() -> u128 {
    let mut next = seed;
    move || {
        next = next.wrapping_add(1);
        next
    }
}

/// The workspace a save with `options` writes: `workspace` itself with
/// [`UidChoice::Keep`], or when no file gets a new UID; with
/// [`UidChoice::NewSop`], a copy with the new SOP Instance UIDs and their
/// reference updates applied as one more pending command (see the module
/// documentation). `workspace` is not changed.
pub fn prepare<'a>(workspace: &'a Workspace, options: &SaveOptions) -> Cow<'a, Workspace> {
    if options.uids == UidChoice::Keep {
        return Cow::Borrowed(workspace);
    }
    let files = new_uid_files(workspace);
    if files.is_empty() {
        return Cow::Borrowed(workspace);
    }
    let mut prepared = workspace.clone();
    let kinds = UidKinds {
        sop: true,
        ..UidKinds::default()
    };
    match prepared.regenerate_uids_with(
        &files,
        kinds,
        &DuplicatePicks::new(),
        &JoinedUids::new(),
        Source::User,
        &mut numbers(options.uid_seed),
    ) {
        Ok(_) => Cow::Owned(prepared),
        // Nothing to change ([`sigiledit_model::ApplyError::Empty`]), as for files with no
        // SOP Instance UID; any other refusal leaves the UIDs as they are,
        // as Keep does.
        Err(_) => Cow::Borrowed(workspace),
    }
}

/// What the dialog says under the UID choice: nothing with
/// [`UidChoice::Keep`]; with [`UidChoice::NewSop`], that references in
/// files that are not loaded are not updated ([`UNLOADED_FILES_NOTE`]),
/// then, for each edited file whose old SOP Instance UID other loaded
/// files share, how many references to it are left unchanged
/// ([`sigiledit_model::shared_uid_note`]). Reads `workspace` as loaded,
/// pending edits included.
pub fn uid_notes(workspace: &Workspace, options: &SaveOptions) -> Vec<String> {
    if options.uids == UidChoice::Keep {
        return Vec::new();
    }
    let mut notes = vec![UNLOADED_FILES_NOTE.to_owned()];
    let mut seen: Vec<String> = Vec::new();
    for file in new_uid_files(workspace) {
        let Some(old) = workspace.get(file).and_then(|open| own_sop_uid(&open.file)) else {
            continue;
        };
        if seen.contains(&old) {
            continue;
        }
        let scan = scan_references(workspace, TargetKind::SopInstance, &old, None);
        if let Some(note) = scan.shared_note() {
            notes.push(note);
        }
        seen.push(old);
    }
    notes
}

/// The file's own SOP Instance UID, without padding; `None` when it has
/// none.
fn own_sop_uid(file: &sigiledit_dicom::DicomFile) -> Option<String> {
    match file
        .body
        .get(SOP_INSTANCE_UID)
        .map(|element| &element.value)
    {
        Some(sigiledit_dicom::Value::Bytes(bytes)) => {
            let uid = String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned();
            (!uid.is_empty()).then_some(uid)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{SaveMode, plan};
    use crate::test_disk::{TestDisk, opened, set};
    use sigiledit_dicom::{DicomFile, Value};
    use sigiledit_model::{CommandKind, Edit, ReferenceHit};
    use sigiledit_standard::vr::is_uid;
    use std::path::PathBuf;

    /// (0002,0003) Media Storage SOP Instance UID.
    const MEDIA_STORAGE: u32 = 0x0002_0003;
    /// (0020,000D) Study, (0020,000E) Series and (0020,0052) Frame of
    /// Reference UIDs, and (0008,0016) SOP Class UID.
    const OTHER_UIDS: [u32; 4] = [0x0020_000D, 0x0020_000E, 0x0020_0052, 0x0008_0016];

    fn new_sop(seed: u128) -> SaveOptions {
        SaveOptions {
            uids: UidChoice::NewSop,
            uid_seed: seed,
            ..SaveOptions::new("2026-12-07")
        }
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned()
    }

    /// The value of `tag` at the top level of the body, or in the meta
    /// group for a group 0002 tag; empty when absent.
    fn value(file: &DicomFile, tag: u32) -> String {
        let set = if tag >> 16 == 0x0002 {
            &file.meta
        } else {
            &file.body
        };
        match set.get(tag).map(|element| &element.value) {
            Some(Value::Bytes(bytes)) => text(bytes),
            _ => String::new(),
        }
    }

    fn sop(workspace: &Workspace, file: FileId) -> String {
        value(&workspace.get(file).unwrap().file, SOP_INSTANCE_UID)
    }

    /// The value of the referencing element `hit` names.
    fn at(workspace: &Workspace, hit: &ReferenceHit) -> String {
        let open = workspace.get(hit.file).unwrap();
        match &hit.path.element(&open.file).unwrap().value {
            Value::Bytes(bytes) => text(bytes),
            other => panic!("not a value: {other:?}"),
        }
    }

    fn files(workspace: &Workspace) -> Vec<(FileId, DicomFile)> {
        workspace
            .files()
            .iter()
            .map(|open| (open.id, open.file.clone()))
            .collect()
    }

    // @req-6.2 @unit: Keep writes the workspace as it is.
    #[test]
    fn keep_uses_the_workspace_as_loaded() {
        let (_disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let options = SaveOptions::new("2026-12-07");
        assert_eq!(options.uids, UidChoice::Keep);
        assert!(matches!(prepare(&workspace, &options), Cow::Borrowed(_)));
        assert!(uid_notes(&workspace, &options).is_empty());
        // Nothing pending: nothing to give a new UID, whatever the choice.
        let (_disk, workspace) = opened();
        assert!(matches!(prepare(&workspace, &new_sop(0)), Cow::Borrowed(_)));
    }

    // @req-6.2 @unit: each edited file gets a new valid SOP Instance UID,
    // which (0002,0003) follows; unedited files, and every other UID, are
    // unchanged.
    #[test]
    fn edited_files_get_new_sop_instance_uids_and_nothing_else_changes() {
        let (_disk, mut workspace) = opened();
        let edited = set(&mut workspace, &["ct/ct-001.dcm", "rt/rtplan-01.dcm"]);
        let prepared = prepare(&workspace, &new_sop(41));
        let Cow::Owned(prepared) = prepared else {
            panic!("a prepared copy");
        };
        for open in workspace.files() {
            let old = &open.file;
            let new = &prepared.get(open.id).unwrap().file;
            for tag in OTHER_UIDS {
                assert_eq!(value(old, tag), value(new, tag), "{tag:08X}");
            }
            if edited.contains(&open.id) {
                let uid = value(new, SOP_INSTANCE_UID);
                assert!(is_uid(&uid), "{uid}");
                assert_ne!(uid, value(old, SOP_INSTANCE_UID));
                assert_eq!(value(new, MEDIA_STORAGE), uid);
            } else {
                assert_eq!(
                    value(old, SOP_INSTANCE_UID),
                    value(new, SOP_INSTANCE_UID),
                    "{}",
                    open.location.file_name()
                );
            }
        }
        // One more command, never staged in the workspace itself.
        assert_eq!(prepared.pending().len(), workspace.pending().len() + 1);
        assert_eq!(
            prepared.pending().last().unwrap().kind,
            CommandKind::RegenerateUids
        );
        assert_eq!(new_uid_files(&workspace), edited);
    }

    // @req-6.2 @unit: every reference to a changed UID in the loaded files
    // holds the new one, so none is left to the old; the file that holds
    // it keeps its own UID and is written, in both modes.
    #[test]
    fn references_to_a_new_uid_are_updated_and_their_files_written() {
        let (disk, mut workspace) = opened();
        let ct = set(&mut workspace, &["ct/ct-001.dcm"])[0];
        let old = sop(&workspace, ct);
        let scan = scan_references(&workspace, TargetKind::SopInstance, &old, None);
        assert!(!scan.hits.is_empty(), "the structure set references the CT");
        let Cow::Owned(prepared) = prepare(&workspace, &new_sop(7)) else {
            panic!("a prepared copy");
        };
        let new = sop(&prepared, ct);
        for hit in &scan.hits {
            assert_eq!(at(&workspace, hit), old);
            assert_eq!(at(&prepared, hit), new);
            // The referencing file keeps its own UID.
            assert_eq!(sop(&prepared, hit.file), sop(&workspace, hit.file));
            assert!(prepared.pending_files().contains(&hit.file));
        }
        assert!(
            scan_references(&prepared, TargetKind::SopInstance, &old, None)
                .hits
                .is_empty()
        );
        let mut referencing: Vec<FileId> = scan.hits.iter().map(|hit| hit.file).collect();
        referencing.dedup();
        for mode in [SaveMode::InPlace, SaveMode::Copies] {
            let options = SaveOptions {
                mode,
                output_folder: Some(PathBuf::from("/out")),
                ..new_sop(7)
            };
            let plan = plan(&workspace, &options, &disk);
            let written: Vec<FileId> = plan.entries.iter().map(|e| e.file).collect();
            assert!(written.contains(&ct), "{mode:?}");
            for file in &referencing {
                assert!(written.contains(file), "{mode:?}");
            }
            assert_eq!(plan.entries.len(), 1 + referencing.len(), "{mode:?}");
            assert!(plan.entries.iter().all(|entry| entry.edited));
            assert!(plan.is_current(&workspace), "{mode:?}");
        }
        // Keep writes the edited file alone.
        let keep = plan(&workspace, &SaveOptions::new("2026-12-07"), &disk);
        assert_eq!(keep.entries.len(), 1);
    }

    // @req-6.2 @req-6.5 @unit: a reference to an old UID other loaded files
    // share is left unchanged, and the notes say so and that files not
    // loaded are not updated. A SOP Instance UID the user set by hand is
    // kept.
    #[test]
    fn a_shared_uid_is_left_and_a_hand_edited_uid_kept() {
        let (_disk, mut workspace) = opened();
        let ct = set(&mut workspace, &["ct/ct-001.dcm"])[0];
        let old = sop(&workspace, ct);
        let other = workspace
            .files()
            .iter()
            .find(|open| open.location.file_name() == "ct-002.dcm")
            .unwrap()
            .id;
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    other,
                    ElementPath::top(SOP_INSTANCE_UID),
                    old.clone(),
                )],
                Source::User,
            )
            .unwrap();
        assert_eq!(new_uid_files(&workspace), vec![ct]);
        let scan = scan_references(&workspace, TargetKind::SopInstance, &old, None);
        assert!(scan.ambiguous());
        let Cow::Owned(prepared) = prepare(&workspace, &new_sop(3)) else {
            panic!("a prepared copy");
        };
        assert_ne!(sop(&prepared, ct), old);
        // Set by hand: kept.
        assert_eq!(sop(&prepared, other), old);
        for hit in &scan.hits {
            assert_eq!(at(&prepared, hit), old);
        }
        assert_eq!(
            uid_notes(&workspace, &new_sop(3)),
            vec![
                UNLOADED_FILES_NOTE.to_owned(),
                sigiledit_model::shared_uid_note(2, scan.hits.len()),
            ]
        );
        assert!(uid_notes(&workspace, &new_sop(3))[1].contains("Regenerate UIDs"));
    }

    // @req-6.2 @unit: the same seed gives the same UIDs, another seed
    // others.
    #[test]
    fn the_seed_decides_the_new_uids() {
        let (_disk, mut workspace) = opened();
        let ct = set(&mut workspace, &["ct/ct-001.dcm"])[0];
        let a = sop(&prepare(&workspace, &new_sop(5)), ct);
        let b = sop(&prepare(&workspace, &new_sop(5)), ct);
        let c = sop(&prepare(&workspace, &new_sop(6)), ct);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    // @req-6.2 @unit: planning with new UIDs changes nothing in the loaded
    // data, and a DICOMDIR is never given one.
    #[test]
    fn planning_leaves_the_workspace_as_it_was() {
        let (disk, mut workspace) = TestDisk::with_dicomdir();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let before = files(&workspace);
        let pending = workspace.pending().len();
        let plan = plan(&workspace, &new_sop(9), &disk);
        assert!(plan.can_execute());
        assert_eq!(files(&workspace), before);
        assert_eq!(workspace.pending().len(), pending);
        assert!(
            new_uid_files(&workspace)
                .iter()
                .all(|&file| !is_dicomdir(&workspace.get(file).unwrap().file))
        );
    }
}
