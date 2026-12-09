// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Regenerating UIDs across a set (requirements 6.1 and 6.5): new Study,
//! Series, SOP Instance and Frame of Reference UIDs for a set of files,
//! each of the kinds chosen, with every reference to an old UID in the
//! loaded files pointed at its new one, as one command.
//!
//! - **New values.** A Study, Series or Frame of Reference UID is shared by
//!   the files of its study, series or frame: each old value gets one new
//!   value, which every file of the set that holds it takes. A SOP Instance
//!   UID is one file's own: each file gets a new value of its own, also
//!   when several files share one ([`crate::uids::new_uid`]).
//! - **References.** Found by [`ReferenceIndex::scan`] and rewritten by
//!   [`follow_change`], SE-53's scan and rewrite: only the UID value in
//!   each referencing element changes (4.1). Another file's own UID is
//!   never a reference.
//! - **Shared Study, Series and Frame of Reference UIDs** (6.5). When loaded
//!   files outside the set hold an old one too ([`Workspace::shared_uids`]),
//!   only the set's files get the new value and the references to the old
//!   one are left unchanged, so no reference is split from the files it
//!   meant; unless the UID is in [`JoinedUids`] (its box ticked), when
//!   those files join the set for it: they get its new value as well, and
//!   every reference follows.
//! - **Duplicates** (2.7). A reference to a SOP Instance UID several loaded
//!   files share is ambiguous: it changes only when the user picked, in
//!   [`DuplicatePicks`], the file of the set it means; left unpicked, it is
//!   unchanged.
//! - **Media Storage SOP Instance UID** (0002,0003) follows each new SOP
//!   Instance UID on its own line, through [`Workspace::apply`].
//! - **Nothing else.** SOP Class UIDs and every other UID are never changed.
//!
//! [`Workspace::regenerate_uids`] is callable without any dialog, so
//! de-identification and agents can reuse it. Nothing is written to disk.

use std::collections::{HashMap, HashSet};

use sigiledit_dicom::{ElementPath, Value};

use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::references::{
    ReferenceHit, ReferenceIndex, TargetKind, follow_change, kept_uid_note, share_option_text,
};
use crate::rt::plain;
use crate::tags::path::element_at;
use crate::uids::{new_uid, random_u128};
use crate::workspace::{FileId, Workspace};

/// Which UIDs a regeneration gives new values: the four checkboxes of the
/// *Regenerate UIDs* dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UidKinds {
    /// Study Instance UID (0020,000D).
    pub study: bool,
    /// Series Instance UIDs (0020,000E).
    pub series: bool,
    /// SOP Instance UIDs (0008,0018).
    pub sop: bool,
    /// Frame of Reference UID (0020,0052).
    pub frame: bool,
}

impl UidKinds {
    /// All four kinds.
    pub const ALL: UidKinds = UidKinds {
        study: true,
        series: true,
        sop: true,
        frame: true,
    };

    /// Whether `kind` is chosen.
    pub fn contains(self, kind: TargetKind) -> bool {
        match kind {
            TargetKind::Study => self.study,
            TargetKind::Series => self.series,
            TargetKind::SopInstance => self.sop,
            TargetKind::FrameOfReference => self.frame,
        }
    }

    /// Whether any kind is chosen.
    pub fn any(self) -> bool {
        self.study || self.series || self.sop || self.frame
    }

    /// The kinds chosen, in the dialog's order: Study, Series, SOP
    /// Instance, Frame of Reference.
    pub fn kinds(self) -> Vec<TargetKind> {
        [
            TargetKind::Study,
            TargetKind::Series,
            TargetKind::SopInstance,
            TargetKind::FrameOfReference,
        ]
        .into_iter()
        .filter(|kind| self.contains(*kind))
        .collect()
    }
}

/// For each reference to a SOP Instance UID that several loaded files
/// share, the file the user picked it means. A reference not in the map is
/// *Not picked*, and stays unchanged.
pub type DuplicatePicks = HashMap<ReferenceHit, FileId>;

/// The Study, Series and Frame of Reference UIDs, by kind and old value,
/// that the loaded files outside the set are given too: each one's *Also
/// give the N other loaded files…* box ticked, so those files join the set
/// for that UID. Every other [`SharedUid`] is kept by those files, and its
/// references are left unchanged, as the box is unticked by default.
pub type JoinedUids = HashSet<(TargetKind, String)>;

/// A Study, Series or Frame of Reference UID of the set that loaded files
/// outside the set hold too (6.5): what the dialog offers a box for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedUid {
    /// What the UID is of.
    pub kind: TargetKind,
    /// The UID, without padding.
    pub old_uid: String,
    /// The loaded files outside the set that hold it, in load order.
    pub others: Vec<FileId>,
    /// How many references to it the loaded files hold.
    pub references: usize,
}

impl SharedUid {
    /// The box's text: see [`share_option_text`].
    pub fn option_text(&self) -> String {
        share_option_text(self.kind, self.others.len())
    }

    /// The note shown while the box is unticked: see [`kept_uid_note`].
    pub fn kept_note(&self) -> String {
        kept_uid_note(self.kind, self.others.len(), self.references)
    }
}

/// The plain text of `bytes`, without padding.
fn trimmed(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_matches(|c| c == '\0' || c == ' ')
        .to_owned()
}

/// Joins two edits that set the same element, each built from the element
/// as it is now with some of its values replaced: each value is the one
/// either edit changed, `later`'s first. Any other pair of edits keeps
/// `later`.
fn merged(workspace: &Workspace, earlier: Edit, later: Edit) -> Edit {
    let (
        Edit::SetValue {
            file,
            path,
            value: first,
            overridden,
        },
        Edit::SetValue { value: second, .. },
    ) = (&earlier, &later)
    else {
        return later;
    };
    let current = workspace
        .get(*file)
        .and_then(|open| element_at(&open.file, path))
        .and_then(|element| match &element.value {
            Value::Bytes(bytes) => Some(trimmed(bytes)),
            _ => None,
        })
        .unwrap_or_default();
    let (current, first, second) = (
        current.split('\\').collect::<Vec<_>>(),
        trimmed(first),
        trimmed(second),
    );
    let (first, second): (Vec<&str>, Vec<&str>) =
        (first.split('\\').collect(), second.split('\\').collect());
    if first.len() != current.len() || second.len() != current.len() {
        return later;
    }
    let values: Vec<&str> = current
        .iter()
        .zip(first.iter().zip(&second))
        .map(|(now, (a, b))| if b != now { *b } else { *a })
        .collect();
    Edit::SetValue {
        file: *file,
        path: path.clone(),
        value: values.join("\\").into_bytes(),
        overridden: *overridden,
    }
}

impl Workspace {
    /// Gives the open files `files` new UIDs of the `kinds` chosen, and
    /// points every reference to an old UID in the loaded files at its new
    /// one, as one [`CommandKind::RegenerateUids`] command asked for by
    /// `source` (requirements 6.1 and 6.5): see the module documentation.
    /// References to a SOP Instance UID several loaded files share change
    /// only as `picks` says. A Study, Series or Frame of Reference UID that
    /// loaded files outside the set hold too is given to them as well when
    /// it is in `joined`; otherwise they keep it, and the references to it
    /// are left unchanged. Callable without any dialog.
    ///
    /// Refused, with nothing changed, as [`Workspace::apply`] refuses: also
    /// when nothing would change, because no file of the set holds a UID of
    /// a kind chosen.
    pub fn regenerate_uids(
        &mut self,
        files: &[FileId],
        kinds: UidKinds,
        picks: &DuplicatePicks,
        joined: &JoinedUids,
        source: Source,
    ) -> Result<&Command, ApplyError> {
        self.regenerate_uids_with(files, kinds, picks, joined, source, &mut random_u128)
    }

    /// [`Workspace::regenerate_uids`], each new UID made by
    /// [`new_uid`] from the numbers `rng` gives.
    pub fn regenerate_uids_with(
        &mut self,
        files: &[FileId],
        kinds: UidKinds,
        picks: &DuplicatePicks,
        joined: &JoinedUids,
        source: Source,
        rng: &mut impl FnMut() -> u128,
    ) -> Result<&Command, ApplyError> {
        let edits = self.regeneration_edits(files, kinds, picks, joined, rng)?;
        self.apply(CommandKind::RegenerateUids, edits, source)
    }

    /// The edits of a regeneration: see [`Workspace::regenerate_uids_with`].
    /// Each element is set once.
    fn regeneration_edits(
        &self,
        files: &[FileId],
        kinds: UidKinds,
        picks: &DuplicatePicks,
        joined: &JoinedUids,
        rng: &mut impl FnMut() -> u128,
    ) -> Result<Vec<Edit>, ApplyError> {
        let mut set: Vec<FileId> = Vec::with_capacity(files.len());
        for &file in files {
            self.get(file).ok_or(ApplyError::FileNotOpen(file))?;
            if !set.contains(&file) {
                set.push(file);
            }
        }
        let index = ReferenceIndex::build(self);
        // Every UID given, so no two new values are the same.
        let mut given: HashSet<String> = HashSet::new();
        let mut fresh = |old: &str| loop {
            let uid = new_uid(old, rng);
            if given.insert(uid.clone()) {
                return uid;
            }
        };
        let mut edits: Vec<Edit> = Vec::new();
        for kind in kinds.kinds() {
            let own = ElementPath::top(kind.own_tag());
            // Each old value with the files of the set that hold it, in the
            // order first met.
            let mut olds: Vec<(String, Vec<FileId>)> = Vec::new();
            for &file in &set {
                let open = self.get(file).expect("checked above");
                let Some(old) = plain(&open.file.body, kind.own_tag()).filter(|v| !v.is_empty())
                else {
                    continue;
                };
                match olds.iter_mut().find(|(uid, _)| *uid == old) {
                    Some((_, holders)) => holders.push(file),
                    None => olds.push((old, vec![file])),
                }
            }
            for (old, holders) in olds {
                let scan = index.scan(self, kind, &old, None);
                if kind == TargetKind::SopInstance {
                    // A new value for each file. When the old one is shared,
                    // a reference follows only the file it was picked to
                    // mean.
                    for file in holders {
                        let new = fresh(&old);
                        edits.push(Edit::set_value(file, own.clone(), new.clone()));
                        let pick = |hit: &ReferenceHit| picks.get(hit) == Some(&file);
                        let pick: &dyn Fn(&ReferenceHit) -> bool = &pick;
                        edits.extend(follow_change(self, &scan, &set, &new, true, Some(pick)));
                    }
                } else {
                    let new = fresh(&old);
                    for file in holders {
                        edits.push(Edit::set_value(file, own.clone(), new.clone()));
                    }
                    let share = joined.contains(&(kind, old.clone()));
                    edits.extend(follow_change(self, &scan, &set, &new, share, None));
                }
            }
        }
        // An element two rules change, such as a multi-valued reference to
        // two old UIDs, is set once, with both values.
        let mut at: HashMap<(FileId, ElementPath), usize> = HashMap::new();
        let mut unique: Vec<Edit> = Vec::with_capacity(edits.len());
        for edit in edits {
            match at.get(&(edit.file(), edit.path().clone())) {
                Some(&index) => {
                    let earlier = unique[index].clone();
                    unique[index] = merged(self, earlier, edit);
                }
                None => {
                    at.insert((edit.file(), edit.path().clone()), unique.len());
                    unique.push(edit);
                }
            }
        }
        Ok(unique)
    }

    /// The Study, Series and Frame of Reference UIDs of `files` that loaded
    /// files outside them hold too, each with those files and the count of
    /// references to it: Study first, then Series, then Frame of Reference,
    /// each in the order first met. Unknown files are left out.
    pub fn shared_uids(&self, files: &[FileId]) -> Vec<SharedUid> {
        let index = ReferenceIndex::build(self);
        let mut shared = Vec::new();
        for kind in [
            TargetKind::Study,
            TargetKind::Series,
            TargetKind::FrameOfReference,
        ] {
            let mut seen: HashSet<String> = HashSet::new();
            for &file in files {
                let Some(open) = self.get(file) else {
                    continue;
                };
                let Some(old) = plain(&open.file.body, kind.own_tag()).filter(|v| !v.is_empty())
                else {
                    continue;
                };
                if !seen.insert(old.clone()) {
                    continue;
                }
                let scan = index.scan(self, kind, &old, None);
                let others = scan.kept_by(files);
                if !others.is_empty() {
                    shared.push(SharedUid {
                        kind,
                        old_uid: old,
                        others,
                        references: scan.hits.len(),
                    });
                }
            }
        }
        shared
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open::{LoadBatch, Loaded};
    use crate::references::scan_references;
    use crate::workspace::Location;
    use sigiledit_dicom::{DicomFile, LoadMode, PathStep, parse_bytes};
    use sigiledit_standard::vr::is_uid;

    /// (0008,0016) SOP Class UID.
    const SOP_CLASS_UID: u32 = 0x0008_0016;
    /// (0002,0003) Media Storage SOP Instance UID.
    const MEDIA_STORAGE: u32 = 0x0002_0003;

    fn corpus_file(name: &str) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus
            .files
            .iter()
            .find(|f| f.name == name)
            .expect("a corpus file");
        parse_bytes(&file.bytes, LoadMode::HeaderFirst).expect("a good file")
    }

    fn workspace(files: Vec<(&str, DicomFile)>) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: files
                .into_iter()
                .map(|(name, file)| Loaded {
                    location: Location::Disk(format!("/data/{name}").into()),
                    file,
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    /// The structure set, the plan on it and two CT slices: files 0 to 3.
    fn rt_files() -> Workspace {
        workspace(vec![
            ("rtstruct.dcm", corpus_file("good/rtstruct.dcm")),
            ("rtplan.dcm", corpus_file("good/rtplan.dcm")),
            ("ct-1.dcm", corpus_file("good/ct-1.dcm")),
            ("ct-2.dcm", corpus_file("good/ct-2.dcm")),
        ])
    }

    fn all(workspace: &Workspace) -> Vec<FileId> {
        workspace.files().iter().map(|f| f.id).collect()
    }

    /// A counter from `start`: a fixed sequence of numbers.
    fn counter(start: u128) -> impl FnMut() -> u128 {
        let mut next = start;
        move || {
            next += 1;
            next
        }
    }

    fn own(workspace: &Workspace, file: FileId, kind: TargetKind) -> String {
        plain(&workspace.get(file).unwrap().file.body, kind.own_tag()).unwrap_or_default()
    }

    fn at(workspace: &Workspace, file: FileId, path: &ElementPath) -> String {
        match &element_at(&workspace.get(file).unwrap().file, path)
            .unwrap()
            .value
        {
            Value::Bytes(bytes) => trimmed(bytes),
            other => panic!("not a value: {other:?}"),
        }
    }

    fn regenerate(workspace: &mut Workspace, kinds: UidKinds, picks: &DuplicatePicks) -> Command {
        let files = all(workspace);
        workspace
            .regenerate_uids_with(
                &files,
                kinds,
                picks,
                &JoinedUids::new(),
                Source::User,
                &mut counter(100),
            )
            .expect("the command applies")
            .clone()
    }

    /// The plan's Referenced SOP Instance UID of its structure set.
    fn plan_reference() -> ElementPath {
        ElementPath::nested(
            vec![PathStep {
                sequence: 0x300C_0060,
                item: 0,
            }],
            0x0008_1155,
        )
    }

    // @req-6.1 @unit: only the kinds ticked are regenerated, each alone.
    #[test]
    fn only_the_kinds_ticked_change() {
        for kind in TargetKind::ALL {
            let mut workspace = rt_files();
            let before: Vec<Vec<String>> = TargetKind::ALL
                .iter()
                .map(|k| {
                    all(&workspace)
                        .iter()
                        .map(|&f| own(&workspace, f, *k))
                        .collect()
                })
                .collect();
            let kinds = UidKinds {
                study: kind == TargetKind::Study,
                series: kind == TargetKind::Series,
                sop: kind == TargetKind::SopInstance,
                frame: kind == TargetKind::FrameOfReference,
            };
            let command = regenerate(&mut workspace, kinds, &DuplicatePicks::new());
            assert_eq!(command.kind, CommandKind::RegenerateUids);
            for (other, old) in TargetKind::ALL.iter().zip(&before) {
                let now: Vec<String> = all(&workspace)
                    .iter()
                    .map(|&f| own(&workspace, f, *other))
                    .collect();
                if *other == kind {
                    for (now, old) in now.iter().zip(old) {
                        if !old.is_empty() {
                            assert_ne!(now, old, "{kind:?}");
                            assert!(is_uid(now), "{now}");
                        }
                    }
                } else {
                    assert_eq!(&now, old, "{other:?} changed with {kind:?}");
                }
            }
        }
    }

    // @req-6.1 @unit: a Study, Series or Frame of Reference UID shared by
    // files gets one new value; each SOP Instance UID its own.
    #[test]
    fn a_shared_uid_gets_one_new_value() {
        let mut workspace = rt_files();
        let (ct1, ct2) = (FileId(2), FileId(3));
        for kind in [
            TargetKind::Study,
            TargetKind::Series,
            TargetKind::FrameOfReference,
        ] {
            assert_eq!(own(&workspace, ct1, kind), own(&workspace, ct2, kind));
        }
        regenerate(&mut workspace, UidKinds::ALL, &DuplicatePicks::new());
        for kind in [
            TargetKind::Study,
            TargetKind::Series,
            TargetKind::FrameOfReference,
        ] {
            assert_eq!(own(&workspace, ct1, kind), own(&workspace, ct2, kind));
        }
        let sops: HashSet<String> = all(&workspace)
            .iter()
            .map(|&f| own(&workspace, f, TargetKind::SopInstance))
            .collect();
        assert_eq!(sops.len(), 4);
    }

    // @req-6.1 @unit: every reference to an old UID holds the new one, and
    // no SOP Class UID changes.
    #[test]
    fn references_follow_and_sop_classes_do_not_change() {
        let mut workspace = rt_files();
        let classes: Vec<String> = all(&workspace)
            .iter()
            .map(|&f| plain(&workspace.get(f).unwrap().file.body, SOP_CLASS_UID).unwrap())
            .collect();
        let olds: Vec<(TargetKind, String)> = TargetKind::ALL
            .iter()
            .flat_map(|&kind| {
                let workspace = &workspace;
                all(workspace)
                    .into_iter()
                    .map(move |f| (kind, own(workspace, f, kind)))
            })
            .filter(|(_, uid)| !uid.is_empty())
            .collect();
        assert!(
            olds.iter()
                .any(|(kind, old)| scan_references(&workspace, *kind, old, None).references() > 0)
        );
        regenerate(&mut workspace, UidKinds::ALL, &DuplicatePicks::new());
        for (kind, old) in &olds {
            assert_eq!(scan_references(&workspace, *kind, old, None).hits, []);
        }
        let now: Vec<String> = all(&workspace)
            .iter()
            .map(|&f| plain(&workspace.get(f).unwrap().file.body, SOP_CLASS_UID).unwrap())
            .collect();
        assert_eq!(now, classes);
        assert_eq!(
            at(&workspace, FileId(1), &plan_reference()),
            own(&workspace, FileId(0), TargetKind::SopInstance)
        );
    }

    // @req-6.5 @unit: (0002,0003) follows each new SOP Instance UID on its
    // own line, and no other element than the own UIDs, their references
    // and (0002,0003) changes.
    #[test]
    fn media_storage_follows_on_its_own_line_and_nothing_else_changes() {
        let mut workspace = rt_files();
        let command = regenerate(
            &mut workspace,
            UidKinds {
                sop: true,
                ..UidKinds::default()
            },
            &DuplicatePicks::new(),
        );
        let media = ElementPath::top(MEDIA_STORAGE);
        for &file in &all(&workspace) {
            let sop = own(&workspace, file, TargetKind::SopInstance);
            assert_eq!(at(&workspace, file, &media), sop);
            let own_line = command
                .changes
                .iter()
                .position(|c| c.file() == file && *c.path() == ElementPath::top(0x0008_0018))
                .unwrap();
            assert_eq!(command.changes[own_line + 1].path(), &media);
            assert_eq!(command.changes[own_line + 1].file(), file);
        }
        assert_eq!(command.changes.len(), command.description.lines.len());
        // The own UIDs, their (0002,0003) and the plan's reference: the only
        // reference to a SOP Instance among the four files.
        let referencing: Vec<_> = command
            .changes
            .iter()
            .filter(|c| ![0x0008_0018, MEDIA_STORAGE].contains(&c.path().tag))
            .map(|c| (c.file(), c.path().tag))
            .collect();
        assert!(
            referencing.iter().all(|(_, tag)| *tag == 0x0008_1155),
            "{referencing:?}"
        );
        assert!(referencing.contains(&(FileId(1), 0x0008_1155)));
        assert_eq!(command.description.title, "Regenerate UIDs in 4 files");
    }

    // @req-6.1 @unit: one undo puts everything back; redo reapplies it.
    #[test]
    fn one_undo_restores_everything_and_redo_reapplies_it() {
        let mut workspace = rt_files();
        let originals: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
        let command = regenerate(&mut workspace, UidKinds::ALL, &DuplicatePicks::new());
        let changed: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
        assert_eq!(workspace.pending().len(), 1);
        workspace.undo().unwrap();
        let now: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
        assert_eq!(now, originals);
        assert!(workspace.pending().is_empty());
        workspace.redo().unwrap();
        let now: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
        assert_eq!(now, changed);
        assert_eq!(workspace.pending(), [command]);
    }

    // @req-6.1 @unit: nothing to regenerate is refused, with nothing
    // changed.
    #[test]
    fn nothing_chosen_is_refused() {
        let mut workspace = rt_files();
        let files = all(&workspace);
        let refused = workspace.regenerate_uids(
            &files,
            UidKinds::default(),
            &DuplicatePicks::new(),
            &JoinedUids::new(),
            Source::User,
        );
        assert_eq!(refused.err(), Some(ApplyError::Empty));
        assert!(workspace.pending().is_empty());
        let refused = workspace.regenerate_uids(
            &[FileId(9)],
            UidKinds::ALL,
            &DuplicatePicks::new(),
            &JoinedUids::new(),
            Source::User,
        );
        assert_eq!(refused.err(), Some(ApplyError::FileNotOpen(FileId(9))));
    }

    /// Two structure sets that share one SOP Instance UID, and the plan
    /// that references it: files 0, 1 and 2.
    fn duplicates() -> Workspace {
        workspace(vec![
            ("rtstruct.dcm", corpus_file("good/rtstruct.dcm")),
            ("rtstruct-copy.dcm", corpus_file("good/rtstruct.dcm")),
            ("rtplan.dcm", corpus_file("good/rtplan.dcm")),
        ])
    }

    fn the_hit(workspace: &Workspace) -> ReferenceHit {
        let old = own(workspace, FileId(0), TargetKind::SopInstance);
        let scan = scan_references(workspace, TargetKind::SopInstance, &old, None);
        assert!(scan.ambiguous());
        let hit = scan
            .hits
            .iter()
            .find(|hit| {
                hit.file == FileId(2)
                    && hit
                        .path
                        .element_path(&workspace.get(FileId(2)).unwrap().file)
                        == Some(plan_reference())
            })
            .expect("the plan references the structure set");
        hit.clone()
    }

    // @req-6.5 @req-2.7 @unit: a reference left at Not picked stays
    // unchanged, and each sharing file gets a new UID of its own.
    #[test]
    fn an_unpicked_reference_to_a_duplicate_stays_unchanged() {
        let mut workspace = duplicates();
        let old = own(&workspace, FileId(0), TargetKind::SopInstance);
        let sop = UidKinds {
            sop: true,
            ..UidKinds::default()
        };
        regenerate(&mut workspace, sop, &DuplicatePicks::new());
        assert_eq!(at(&workspace, FileId(2), &plan_reference()), old);
        let (a, b) = (
            own(&workspace, FileId(0), TargetKind::SopInstance),
            own(&workspace, FileId(1), TargetKind::SopInstance),
        );
        assert_ne!(a, old);
        assert_ne!(b, old);
        assert_ne!(a, b);
    }

    // @req-6.5 @req-2.7 @unit: a picked reference takes the new UID of the
    // file picked.
    #[test]
    fn a_picked_reference_follows_the_file_picked() {
        let mut workspace = duplicates();
        let picks = DuplicatePicks::from([(the_hit(&workspace), FileId(1))]);
        let sop = UidKinds {
            sop: true,
            ..UidKinds::default()
        };
        regenerate(&mut workspace, sop, &picks);
        assert_eq!(
            at(&workspace, FileId(2), &plan_reference()),
            own(&workspace, FileId(1), TargetKind::SopInstance)
        );
        // Picked to mean a file outside the set: unchanged.
        let mut workspace = duplicates();
        let old = own(&workspace, FileId(0), TargetKind::SopInstance);
        let picks = DuplicatePicks::from([(the_hit(&workspace), FileId(1))]);
        workspace
            .regenerate_uids_with(
                &[FileId(0)],
                sop,
                &picks,
                &JoinedUids::new(),
                Source::User,
                &mut counter(7),
            )
            .unwrap();
        assert_eq!(at(&workspace, FileId(2), &plan_reference()), old);
        assert_eq!(own(&workspace, FileId(1), TargetKind::SopInstance), old);
    }

    const FRAME: UidKinds = UidKinds {
        study: false,
        series: false,
        sop: false,
        frame: true,
    };

    // @req-6.5 @unit: a Frame of Reference shared outside the set is listed
    // with the files that hold it; with its box ticked they get the new UID
    // too and every reference follows.
    #[test]
    fn a_shared_uid_ticked_moves_the_files_outside_the_set() {
        let mut workspace = rt_files();
        let (set, ct1, ct2) = (FileId(0), FileId(2), FileId(3));
        let old = own(&workspace, ct1, TargetKind::FrameOfReference);
        let before = scan_references(&workspace, TargetKind::FrameOfReference, &old, None);
        assert!(before.hits.iter().any(|hit| hit.file == set));
        let shared = workspace.shared_uids(&[ct1]);
        let frame = shared
            .iter()
            .find(|s| s.kind == TargetKind::FrameOfReference)
            .expect("the frame is shared");
        assert_eq!(frame.old_uid, old);
        assert!(frame.others.contains(&ct2));
        assert_eq!(frame.references, before.hits.len());
        // A SOP Instance UID is never listed: it keeps the duplicate rule.
        assert!(shared.iter().all(|s| s.kind != TargetKind::SopInstance));

        workspace
            .regenerate_uids_with(
                &[ct1],
                FRAME,
                &DuplicatePicks::new(),
                &JoinedUids::from([(TargetKind::FrameOfReference, old.clone())]),
                Source::User,
                &mut counter(40),
            )
            .unwrap();
        let new = own(&workspace, ct1, TargetKind::FrameOfReference);
        assert_ne!(new, old);
        assert_eq!(own(&workspace, ct2, TargetKind::FrameOfReference), new);
        assert!(
            scan_references(&workspace, TargetKind::FrameOfReference, &old, None)
                .hits
                .is_empty()
        );
        assert_eq!(
            scan_references(&workspace, TargetKind::FrameOfReference, &new, None).hits,
            before.hits
        );
    }

    // @req-6.5 @unit: with the box unticked (the default), only the set's
    // files get the new UID, the others keep the old one, and no reference
    // changes.
    #[test]
    fn a_shared_uid_unticked_leaves_the_references_alone() {
        let mut workspace = rt_files();
        let (set, ct1, ct2) = (FileId(0), FileId(2), FileId(3));
        let old = own(&workspace, ct1, TargetKind::FrameOfReference);
        let before = scan_references(&workspace, TargetKind::FrameOfReference, &old, None);
        let originals = workspace.get(set).unwrap().file.clone();
        let command = workspace
            .regenerate_uids_with(
                &[ct1],
                FRAME,
                &DuplicatePicks::new(),
                &JoinedUids::new(),
                Source::User,
                &mut counter(40),
            )
            .unwrap()
            .clone();
        assert_eq!(command.files(), std::collections::BTreeSet::from([ct1]));
        assert_ne!(own(&workspace, ct1, TargetKind::FrameOfReference), old);
        assert_eq!(own(&workspace, ct2, TargetKind::FrameOfReference), old);
        assert_eq!(
            scan_references(&workspace, TargetKind::FrameOfReference, &old, None).hits,
            before.hits
        );
        assert_eq!(workspace.get(set).unwrap().file, originals);
    }

    // @req-6.1 @unit: an element that references two old UIDs takes both
    // new ones, set once.
    #[test]
    fn edits_of_one_element_are_merged() {
        let workspace = rt_files();
        let path = ElementPath::top(0x0008_1155);
        let file = FileId(0);
        // Two edits of a three-valued element, each replacing one value.
        let earlier = Edit::set_value(file, path.clone(), "9\\b\\c");
        let later = Edit::set_value(file, path.clone(), "a\\b\\8");
        // With no element there, the values cannot be lined up: the later
        // edit is kept.
        assert_eq!(merged(&workspace, earlier.clone(), later.clone()), later);
        let mut workspace = workspace;
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::InsertElement {
                    file,
                    path: path.clone(),
                    element: sigiledit_dicom::Element {
                        tag: 0x0008_1155,
                        vr: sigiledit_dicom::Vr(*b"UI"),
                        form: sigiledit_dicom::HeaderForm::Explicit16,
                        length: sigiledit_dicom::Length::Defined(6),
                        value: Value::Bytes(b"a\\b\\c\0".to_vec()),
                        private_creator: None,
                        offset: 0,
                    },
                }],
                Source::User,
            )
            .unwrap();
        assert_eq!(
            merged(&workspace, earlier, later),
            Edit::set_value(file, path, "9\\b\\8")
        );
    }
}
