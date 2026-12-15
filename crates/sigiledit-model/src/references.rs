// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! References between the open files (requirements 5.4 and 6.3): the SE-14
//! reference map ([`sigiledit_standard::references_for`]) followed through
//! every open file, each reference resolved to the open files it points at,
//! or found broken.
//!
//! - Only references to a SOP Instance or a Series are followed. A Frame of
//!   Reference only groups objects ([`ReferenceGraph::groups`]), and Study
//!   references are ignored.
//! - A SOP Instance UID or Series Instance UID that several open files share
//!   resolves to all of them (2.7).
//! - A reference is broken when no open file has its UID.
//! - An object is an image series (every open file of one series that is
//!   not an RT object) or one RT object ([`crate::rt::kind`]):
//!   [`object_of`].
//!
//! - Following a UID change (6.4) reads every row of the map, the Study
//!   and Frame of Reference rows included: [`scan_references`] finds every
//!   reference to one UID in the other loaded files, and
//!   [`rewrite_references`] gives the edits that point them at a new one.
//!   Only that scan reads those rows; the graph and the broken-reference
//!   check keep to SOP Instance and Series references.
//! - A Study, Series or Frame of Reference UID changed in only some of the
//!   loaded files that hold it would split their references:
//!   [`follow_change`] either gives the other holders the new UID too, or
//!   leaves the references alone ([`kept_uid_note`]).
//!
//! [`ReferenceIndex::broken`] lists every object with a broken reference,
//! for Tools › Check References…; [`ReferenceGraph::build`] gives the
//! reference graph's nodes, arrows and Frame of Reference groups. Both read
//! the files as the workspace holds them, pending edits included. Nothing
//! here changes a file: [`rewrite_references`] only builds the edits.

use std::collections::{HashMap, HashSet};

use sigiledit_dicom::{DataSet, DicomFile, Element, ElementPath, Value};
use sigiledit_standard::{Reference, ReferenceTarget};

use crate::commands::Edit;
use crate::rt::{self, RtKind, plain, sequence_items};
use crate::tags::{NodePath, Part};
use crate::text::charset_of;
use crate::tree::labels::count_text;
use crate::tree::{PatientKey, SeriesKey, series_key};
use crate::workspace::{FileId, OpenFile, Workspace};

/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;
/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0008,0060) Modality.
const MODALITY: u32 = 0x0008_0060;
/// (0008,1150) Referenced SOP Class UID.
const REFERENCED_SOP_CLASS_UID: u32 = 0x0008_1150;
/// (0020,000D) Study Instance UID.
const STUDY_INSTANCE_UID: u32 = 0x0020_000D;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;
/// (0020,0052) Frame of Reference UID.
const FRAME_OF_REFERENCE_UID: u32 = 0x0020_0052;
/// (0070,0308) Registration Sequence.
const REGISTRATION_SEQUENCE: u32 = 0x0070_0308;
/// (300A,0002) RT Plan Label.
const RT_PLAN_LABEL: u32 = 0x300A_0002;
/// (3004,000A) Dose Summation Type.
const DOSE_SUMMATION_TYPE: u32 = 0x3004_000A;

/// What a reference points at.
///
/// [`ReferenceIndex::references_of`], the graph and the broken-reference
/// check follow only [`TargetKind::SopInstance`] and [`TargetKind::Series`]
/// references; [`scan_references`] reads all four.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TargetKind {
    /// Another object's SOP Instance UID.
    SopInstance,
    /// A Series Instance UID.
    Series,
    /// A Study Instance UID.
    Study,
    /// A Frame of Reference UID.
    FrameOfReference,
}

impl TargetKind {
    /// Every kind, in the order the Standard's identity UIDs are listed.
    pub const ALL: [TargetKind; 4] = [
        TargetKind::SopInstance,
        TargetKind::Series,
        TargetKind::Study,
        TargetKind::FrameOfReference,
    ];

    /// The kind of a map row's target.
    fn of(target: ReferenceTarget) -> Self {
        match target {
            ReferenceTarget::SopInstance => TargetKind::SopInstance,
            ReferenceTarget::Series => TargetKind::Series,
            ReferenceTarget::Study => TargetKind::Study,
            ReferenceTarget::FrameOfReference => TargetKind::FrameOfReference,
        }
    }

    /// Whether [`ReferenceIndex::references_of`] follows references of this
    /// kind: SOP Instance and Series references only.
    fn followed(self) -> bool {
        matches!(self, TargetKind::SopInstance | TargetKind::Series)
    }

    /// The tag of a file's own UID of this kind, at the top level of its
    /// body: (0008,0018), (0020,000E), (0020,000D) or (0020,0052).
    pub fn own_tag(self) -> u32 {
        match self {
            TargetKind::SopInstance => SOP_INSTANCE_UID,
            TargetKind::Series => SERIES_INSTANCE_UID,
            TargetKind::Study => STUDY_INSTANCE_UID,
            TargetKind::FrameOfReference => FRAME_OF_REFERENCE_UID,
        }
    }

    /// The kind whose own UID has `tag`: see [`TargetKind::own_tag`].
    pub fn of_own_tag(tag: u32) -> Option<Self> {
        TargetKind::ALL
            .into_iter()
            .find(|kind| kind.own_tag() == tag)
    }

    /// The UID's name: *SOP Instance UID*, *Series Instance UID*, *Study
    /// Instance UID* or *Frame of Reference UID*.
    pub fn uid_name(self) -> &'static str {
        match self {
            TargetKind::SopInstance => "SOP Instance UID",
            TargetKind::Series => "Series Instance UID",
            TargetKind::Study => "Study Instance UID",
            TargetKind::FrameOfReference => "Frame of Reference UID",
        }
    }
}

/// Where a reference leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// The open files that have the UID, in load order. Never empty.
    Found(Vec<FileId>),
    /// No open file has it: the reference is broken.
    Missing,
}

/// One value of one referencing attribute of one file, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedReference {
    /// The file that holds the reference.
    pub file: FileId,
    /// The element that holds the UID.
    pub path: NodePath,
    /// The row of the reference map the element is at.
    pub row: &'static Reference,
    /// What the UID is of.
    pub kind: TargetKind,
    /// The UID, without padding.
    pub uid: String,
    /// The Referenced SOP Class UID (0008,1150) beside it in the same item,
    /// when there is one.
    pub class: Option<String>,
    /// The open files it leads to, or none.
    pub resolved: Resolved,
}

/// One row of the map, its path parsed once.
#[derive(Clone, Debug)]
struct MapRow {
    tags: Vec<u32>,
    kind: TargetKind,
    reference: &'static Reference,
}

/// The rows of one IOD that are followed, the paths of its Frame of
/// Reference rows, and every row of the four kinds, for the reference scan
/// alone, in map order.
#[derive(Clone, Debug, Default)]
struct IodRows {
    followed: Vec<MapRow>,
    frames: Vec<Vec<u32>>,
    rewritable: Vec<MapRow>,
}

impl IodRows {
    /// The rows of the IOD whose module table is labelled `iod`. A row
    /// whose path does not parse, or that repeats a path already listed, is
    /// left out.
    fn of(iod: &str) -> Self {
        let mut rows = IodRows::default();
        let mut seen = HashSet::new();
        let mut seen_rewritable = HashSet::new();
        for reference in sigiledit_standard::references_for(iod) {
            let Some(tags) = reference
                .path
                .iter()
                .map(|tag| sigiledit_standard::vr::parse_tag(tag))
                .collect::<Option<Vec<u32>>>()
            else {
                continue;
            };
            if tags.is_empty() {
                continue;
            }
            let kind = TargetKind::of(reference.target);
            if seen_rewritable.insert(tags.clone()) {
                rows.rewritable.push(MapRow {
                    tags: tags.clone(),
                    kind,
                    reference,
                });
            }
            if reference.target == ReferenceTarget::FrameOfReference {
                if !rows.frames.contains(&tags) {
                    rows.frames.push(tags);
                }
                continue;
            }
            if !kind.followed() {
                continue;
            }
            if seen.insert(tags.clone()) {
                rows.followed.push(MapRow {
                    tags,
                    kind,
                    reference,
                });
            }
        }
        rows
    }
}

/// The IOD table of `file`, by its SOP Class UID; `None` without one, or
/// for a class the bundled standard does not know.
fn iod_of(file: &DicomFile) -> Option<&'static str> {
    let class = plain(&file.body, SOP_CLASS_UID)?;
    sigiledit_standard::sop_class(&class).map(|class| class.iod.as_str())
}

/// Every value of `element`, each without padding, the empty ones left
/// out. None for a sequence.
fn element_values(element: &Element) -> Vec<String> {
    let Value::Bytes(bytes) = &element.value else {
        return Vec::new();
    };
    String::from_utf8_lossy(bytes)
        .split('\\')
        .map(|value| value.trim_matches(|c| c == '\0' || c == ' ').to_owned())
        .filter(|value| !value.is_empty())
        .collect()
}

/// One leaf element reached along a path: where it is, the data set it is
/// in, and the element.
struct Leaf<'a> {
    path: NodePath,
    data_set: &'a DataSet,
    element: &'a Element,
}

/// Every element at `tags` in `file`'s body: every element with the
/// path's first tag at the top level, then, in every item of each, every
/// element with the next tag, and so on.
fn walk<'a>(file: &'a DicomFile, tags: &[u32]) -> Vec<Leaf<'a>> {
    let mut leaves = Vec::new();
    let Some((&first, rest)) = tags.split_first() else {
        return leaves;
    };
    for (index, element) in file.body.elements.iter().enumerate() {
        if element.tag == first {
            let path = NodePath::top(Part::Body, index, first);
            descend(path, &file.body, element, rest, &mut leaves);
        }
    }
    leaves
}

/// Goes on from `element`, at `path` in `data_set`, along `rest`.
fn descend<'a>(
    path: NodePath,
    data_set: &'a DataSet,
    element: &'a Element,
    rest: &[u32],
    leaves: &mut Vec<Leaf<'a>>,
) {
    let Some((&next, rest)) = rest.split_first() else {
        leaves.push(Leaf {
            path,
            data_set,
            element,
        });
        return;
    };
    for (item_index, item) in sequence_items(element).iter().enumerate() {
        let Some(item_path) = path.item_at(item_index) else {
            continue;
        };
        for (index, child) in item.data_set.elements.iter().enumerate() {
            if child.tag != next {
                continue;
            }
            if let Some(child_path) = item_path.element_at(index, next) {
                descend(child_path, &item.data_set, child, rest, leaves);
            }
        }
    }
}

/// The open files' SOP Instance, Series Instance, Study Instance and Frame
/// of Reference UIDs, read once, and the reference map's rows of each IOD
/// the files are of, parsed once.
#[derive(Debug, Default)]
pub struct ReferenceIndex {
    by_sop: HashMap<String, Vec<FileId>>,
    by_series: HashMap<String, Vec<FileId>>,
    by_study: HashMap<String, Vec<FileId>>,
    by_frame: HashMap<String, Vec<FileId>>,
    rows: HashMap<&'static str, IodRows>,
}

impl ReferenceIndex {
    /// Reads `workspace`'s open files, as they are now.
    pub fn build(workspace: &Workspace) -> Self {
        let mut index = ReferenceIndex::default();
        for open in workspace.files() {
            let body = &open.file.body;
            if let Some(uid) = plain(body, SOP_INSTANCE_UID).filter(|uid| !uid.is_empty()) {
                index.by_sop.entry(uid).or_default().push(open.id);
            }
            if let Some(uid) = plain(body, SERIES_INSTANCE_UID).filter(|uid| !uid.is_empty()) {
                index.by_series.entry(uid).or_default().push(open.id);
            }
            if let Some(uid) = plain(body, STUDY_INSTANCE_UID).filter(|uid| !uid.is_empty()) {
                index.by_study.entry(uid).or_default().push(open.id);
            }
            if let Some(uid) = plain(body, FRAME_OF_REFERENCE_UID).filter(|uid| !uid.is_empty()) {
                index.by_frame.entry(uid).or_default().push(open.id);
            }
            if let Some(iod) = iod_of(&open.file) {
                index.rows.entry(iod).or_insert_with(|| IodRows::of(iod));
            }
        }
        index
    }

    /// The map rows of `file`'s IOD; `None` for a file outside the map.
    fn rows_of(&self, file: &DicomFile) -> Option<&IodRows> {
        self.rows.get(iod_of(file)?)
    }

    /// Where `uid`, of `kind`, leads among the open files: the files whose
    /// own UID of that kind ([`TargetKind::own_tag`]) it is.
    pub fn resolve(&self, kind: TargetKind, uid: &str) -> Resolved {
        let map = match kind {
            TargetKind::SopInstance => &self.by_sop,
            TargetKind::Series => &self.by_series,
            TargetKind::Study => &self.by_study,
            TargetKind::FrameOfReference => &self.by_frame,
        };
        match map.get(uid) {
            Some(files) if !files.is_empty() => Resolved::Found(files.clone()),
            _ => Resolved::Missing,
        }
    }

    /// Every SOP Instance and Series reference the open file `id` holds,
    /// one per value, in map order and, within a row, in file order. None
    /// for a file without a SOP class, or of a class outside the map.
    pub fn references_of(&self, workspace: &Workspace, id: FileId) -> Vec<ResolvedReference> {
        let Some(open) = workspace.get(id) else {
            return Vec::new();
        };
        let Some(rows) = self.rows_of(&open.file) else {
            return Vec::new();
        };
        let mut references = Vec::new();
        for row in &rows.followed {
            for leaf in walk(&open.file, &row.tags) {
                let class = plain(leaf.data_set, REFERENCED_SOP_CLASS_UID)
                    .filter(|class| !class.is_empty());
                for uid in element_values(leaf.element) {
                    references.push(ResolvedReference {
                        file: id,
                        path: leaf.path.clone(),
                        row: row.reference,
                        kind: row.kind,
                        resolved: self.resolve(row.kind, &uid),
                        uid,
                        class: class.clone(),
                    });
                }
            }
        }
        references
    }

    /// The Frame of Reference of `file`: its top-level Frame of Reference
    /// UID (0020,0052); otherwise the first value at a Frame of Reference
    /// row of the map, in map order; otherwise none.
    pub fn frame_of_reference(&self, file: &DicomFile) -> Option<String> {
        if let Some(uid) = plain(&file.body, FRAME_OF_REFERENCE_UID).filter(|uid| !uid.is_empty()) {
            return Some(uid);
        }
        let rows = self.rows_of(file)?;
        rows.frames.iter().find_map(|tags| {
            walk(file, tags)
                .iter()
                .flat_map(|leaf| element_values(leaf.element))
                .next()
        })
    }

    /// Every object with a broken reference, in the order of its first
    /// file in load order, each with what it points at that no open file
    /// has, once per kind and UID, in the order first met.
    pub fn broken(&self, workspace: &Workspace) -> Vec<BrokenObject> {
        let references: Vec<_> = workspace
            .files()
            .iter()
            .map(|open| (open, self.references_of(workspace, open.id)))
            .collect();
        broken_of(&references)
    }
}

/// One reference to the UID a [`ReferenceScan`] looked for: one value of
/// one referencing element of one loaded file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReferenceHit {
    /// The file that holds the reference.
    pub file: FileId,
    /// The referencing element, at any depth of sequences.
    pub path: NodePath,
    /// Which of the element's values it is, from 0, counting the empty
    /// ones: a multi-valued element can hold the UID more than once.
    pub value: usize,
}

/// Every reference to one UID in the loaded files but the edited one
/// (6.4): what [`scan_references`] found, and what following a change of
/// that UID would change.
///
/// The rules of 6.5 live here, so that every place that changes a UID says
/// the same:
///
/// - When the old UID is a SOP Instance UID that more than one loaded file
///   has as its own, a reference to it is ambiguous (2.7): the scan is
///   [`ReferenceScan::ambiguous`], nothing will change, and the references
///   are [`ReferenceScan::left_unchanged`] (see [`shared_uid_note`]). Study,
///   Series and Frame of Reference UIDs are shared by many files by design,
///   and are never ambiguous: when loaded files outside the change also
///   hold the old one ([`ReferenceScan::kept_by`]), [`follow_change`] either
///   gives them the new UID as well or leaves every reference unchanged.
/// - References in files that are not loaded are not found
///   ([`UNLOADED_FILES_NOTE`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceScan {
    /// What the UID is of.
    pub kind: TargetKind,
    /// The UID looked for, without padding.
    pub old_uid: String,
    /// The file whose own UID changes, whose own copy is not a reference.
    pub edited: Option<FileId>,
    /// Every reference found, by file in load order, then in map order and,
    /// within a row, in file order.
    pub hits: Vec<ReferenceHit>,
    /// How many loaded files have the UID as their own UID of `kind`, the
    /// edited file included.
    pub sharing: usize,
    /// Those files, in load order.
    pub holders: Vec<FileId>,
}

impl ReferenceScan {
    /// Whether the references are ambiguous and so left unchanged: the old
    /// UID is a SOP Instance UID that more than one loaded file has.
    pub fn ambiguous(&self) -> bool {
        self.kind == TargetKind::SopInstance && self.sharing > 1
    }

    /// N: how many references will change. 0 when [`Self::ambiguous`].
    pub fn references(&self) -> usize {
        if self.ambiguous() { 0 } else { self.hits.len() }
    }

    /// M: in how many files the references that will change are. 0 when
    /// [`Self::ambiguous`].
    pub fn files(&self) -> usize {
        if self.ambiguous() {
            0
        } else {
            self.hits
                .iter()
                .map(|hit| hit.file)
                .collect::<HashSet<_>>()
                .len()
        }
    }

    /// How many references are left unchanged because the old UID is
    /// shared: every reference found when [`Self::ambiguous`], else none.
    pub fn left_unchanged(&self) -> usize {
        if self.ambiguous() { self.hits.len() } else { 0 }
    }

    /// The option's text: see [`option_text`].
    pub fn option_text(&self) -> String {
        option_text(self.references(), self.files())
    }

    /// Whether following can change anything: at least one reference will.
    pub fn enabled(&self) -> bool {
        self.references() > 0
    }

    /// The note on the references left unchanged, when the old UID is
    /// shared: see [`shared_uid_note`].
    pub fn shared_note(&self) -> Option<String> {
        self.ambiguous()
            .then(|| shared_uid_note(self.sharing, self.left_unchanged()))
    }

    /// The loaded files outside `set` that have the old UID as their own,
    /// in load order: the files that keep it when only `set`'s files get a
    /// new one. Always none for a SOP Instance UID, which keeps the
    /// duplicate rule ([`Self::ambiguous`]) instead.
    pub fn kept_by(&self, set: &[FileId]) -> Vec<FileId> {
        if self.kind == TargetKind::SopInstance {
            return Vec::new();
        }
        self.holders
            .iter()
            .copied()
            .filter(|file| !set.contains(file))
            .collect()
    }

    /// Whether following a change made in `set`'s files leaves every
    /// reference unchanged because loaded files outside `set` keep the old
    /// UID: some do ([`Self::kept_by`]) and they are not given the new one
    /// (`share`, the [`share_option_text`] box, unticked). See
    /// [`follow_change`].
    pub fn kept(&self, set: &[FileId], share: bool) -> bool {
        !share && !self.kept_by(set).is_empty()
    }

    /// N, for a change made in `set`'s files with the [`share_option_text`]
    /// box `share`: [`Self::references`], or 0 when [`Self::kept`].
    pub fn followed_references(&self, set: &[FileId], share: bool) -> usize {
        if self.kept(set, share) {
            0
        } else {
            self.references()
        }
    }

    /// M, for a change made in `set`'s files with the [`share_option_text`]
    /// box `share`: [`Self::files`], or 0 when [`Self::kept`].
    pub fn followed_files(&self, set: &[FileId], share: bool) -> usize {
        if self.kept(set, share) {
            0
        } else {
            self.files()
        }
    }

    /// The option's text for a change made in `set`'s files with the
    /// [`share_option_text`] box `share`: it counts only the references
    /// that will change.
    pub fn followed_option_text(&self, set: &[FileId], share: bool) -> String {
        option_text(
            self.followed_references(set, share),
            self.followed_files(set, share),
        )
    }
}

/// What every place that updates references says of the files that are
/// not loaded (6.5).
pub const UNLOADED_FILES_NOTE: &str = "References in files that are not loaded are not updated.";

/// The option to follow a UID change (6.4): *Also update 3 references to
/// the old UID in 2 other loaded files*, singular for 1.
pub fn option_text(references: usize, files: usize) -> String {
    format!(
        "Also update {} to the old UID in {}",
        count_text(references, "reference", "references"),
        count_text(files, "other loaded file", "other loaded files"),
    )
}

/// What a place that updates references says when the old SOP Instance
/// UID is shared by `files` loaded files (6.5, 2.7), so its `references`
/// are left unchanged; it points to Regenerate UIDs, where the user picks
/// the file each reference means.
pub fn shared_uid_note(files: usize, references: usize) -> String {
    format!(
        "{} share the old UID, so {} to it {} left unchanged. Use Tools › Regenerate UIDs… to \
         pick the file each reference means.",
        count_text(files, "loaded file", "loaded files"),
        count_text(references, "reference", "references"),
        if references == 1 { "is" } else { "are" },
    )
}

/// The checkbox offered when a Study, Series or Frame of Reference UID
/// changes in only some of the `files` + 1 loaded files that hold it: *Also
/// give the 2 other loaded files with this Frame of Reference UID the new
/// UID*, singular for 1. Unticked by default; see [`follow_change`].
pub fn share_option_text(kind: TargetKind, files: usize) -> String {
    format!(
        "Also give the {} with this {} the new UID",
        count_text(files, "other loaded file", "other loaded files"),
        kind.uid_name(),
    )
}

/// What a place that changes a Study, Series or Frame of Reference UID
/// says when the [`share_option_text`] box is unticked: the `files` other
/// loaded files keep the old UID, so its `references` are left unchanged
/// ([`follow_change`]). Worded as [`shared_uid_note`] is.
pub fn kept_uid_note(kind: TargetKind, files: usize, references: usize) -> String {
    format!(
        "{} {} the old {}, so {} to it {} left unchanged.",
        count_text(files, "other loaded file", "other loaded files"),
        if files == 1 { "keeps" } else { "keep" },
        kind.uid_name(),
        count_text(references, "reference", "references"),
        if references == 1 { "is" } else { "are" },
    )
}

impl ReferenceIndex {
    /// Every reference to `old_uid`, of `kind`, in the open files but
    /// `edited`: see [`scan_references`].
    pub fn scan(
        &self,
        workspace: &Workspace,
        kind: TargetKind,
        old_uid: &str,
        edited: Option<FileId>,
    ) -> ReferenceScan {
        let old_uid = old_uid.trim_matches(|c| c == '\0' || c == ' ').to_owned();
        let mut scan = ReferenceScan {
            kind,
            edited,
            hits: Vec::new(),
            sharing: 0,
            holders: Vec::new(),
            old_uid,
        };
        if scan.old_uid.is_empty() {
            return scan;
        }
        if let Resolved::Found(files) = self.resolve(kind, &scan.old_uid) {
            scan.sharing = files.len();
            scan.holders = files;
        }
        for open in workspace.files() {
            if Some(open.id) == edited {
                continue;
            }
            let Some(rows) = self.rows_of(&open.file) else {
                continue;
            };
            for row in rows.rewritable.iter().filter(|row| row.kind == kind) {
                for leaf in walk(&open.file, &row.tags) {
                    // Only an element an edit can address can be rewritten.
                    if leaf.path.element_path(&open.file).is_none() {
                        continue;
                    }
                    let Value::Bytes(bytes) = &leaf.element.value else {
                        continue;
                    };
                    for (value, uid) in String::from_utf8_lossy(bytes).split('\\').enumerate() {
                        if uid.trim_matches(|c| c == '\0' || c == ' ') == scan.old_uid {
                            scan.hits.push(ReferenceHit {
                                file: open.id,
                                path: leaf.path.clone(),
                                value,
                            });
                        }
                    }
                }
            }
        }
        scan
    }
}

/// Every reference to `old_uid`, a UID of `kind`, in the loaded files but
/// `edited` (6.4): every element of the reference map's rows of that kind,
/// sequence-nested ones included, whose value, or one of whose values, is
/// the UID. Another file's own UID of that kind is not a reference (a Study
/// Instance UID scan never lists another file's (0020,000D)), nor is
/// `edited`'s own copy, or its Media Storage SOP Instance UID.
///
/// Read only, pending edits included; callable without any dialog, so
/// every place that changes a UID scans the same way.
pub fn scan_references(
    workspace: &Workspace,
    kind: TargetKind,
    old_uid: &str,
    edited: Option<FileId>,
) -> ReferenceScan {
    ReferenceIndex::build(workspace).scan(workspace, kind, old_uid, edited)
}

/// The edits that point the references `scan` found at `new_uid` (6.4):
/// one [`Edit::SetValue`] per referencing element, holding its value with
/// only the values that were the old UID replaced. Every other value of a
/// multi-valued element stays as it was, and no other element is touched
/// (4.1). The bytes go unpadded, so the file pads them as the element's VR
/// requires.
///
/// When the scan is [`ReferenceScan::ambiguous`], a reference changes only
/// when `pick` says it means the file whose UID changes; without `pick`,
/// none does, and nothing is returned. Nothing here changes a file: the
/// caller applies the edits, as one command with its own.
pub fn rewrite_references(
    workspace: &Workspace,
    scan: &ReferenceScan,
    new_uid: &str,
    pick: Option<&dyn Fn(&ReferenceHit) -> bool>,
) -> Vec<Edit> {
    let new_uid = new_uid.trim_matches(|c| c == '\0' || c == ' ');
    let chosen = scan
        .hits
        .iter()
        .filter(|hit| !scan.ambiguous() || pick.is_some_and(|pick| pick(hit)));
    // The values to replace in each element, the elements in the order
    // first met.
    let mut elements: Vec<(FileId, &NodePath, Vec<usize>)> = Vec::new();
    for hit in chosen {
        match elements
            .iter_mut()
            .find(|(file, path, _)| *file == hit.file && *path == &hit.path)
        {
            Some((_, _, values)) => values.push(hit.value),
            None => elements.push((hit.file, &hit.path, vec![hit.value])),
        }
    }
    let mut edits = Vec::with_capacity(elements.len());
    for (file, path, values) in elements {
        let Some(open) = workspace.get(file) else {
            continue;
        };
        let (Some(element_path), Some(element)) =
            (path.element_path(&open.file), path.element(&open.file))
        else {
            continue;
        };
        let Value::Bytes(bytes) = &element.value else {
            continue;
        };
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_end_matches(['\0', ' ']);
        let mut changed = false;
        let rewritten: Vec<&str> = text
            .split('\\')
            .enumerate()
            .map(|(index, uid)| {
                if values.contains(&index)
                    && uid.trim_matches(|c| c == '\0' || c == ' ') == scan.old_uid
                {
                    changed = true;
                    new_uid
                } else {
                    uid
                }
            })
            .collect();
        if changed {
            edits.push(Edit::set_value(
                file,
                element_path,
                rewritten.join("\\").into_bytes(),
            ));
        }
    }
    edits
}

/// The edits that follow a change of `scan`'s old UID to `new_uid` made in
/// the files of `set` (6.4, 6.5): what every place that changes a UID adds
/// to its own edits of `set`'s files.
///
/// - When no loaded file outside `set` holds the old UID as its own
///   ([`ReferenceScan::kept_by`]; always so for a SOP Instance UID), the
///   references [`rewrite_references`] gives, `pick` deciding ambiguous
///   ones.
/// - When some do, without `share` (the [`share_option_text`] box,
///   unticked by default): nothing. Those files keep the old UID, and the
///   references to it stay with them ([`kept_uid_note`],
///   [`ReferenceScan::kept`]).
/// - When some do, with `share`: each of them gets `new_uid` as its own UID
///   of the kind too, then every reference follows. No loaded file keeps
///   the old UID.
///
/// Nothing here changes a file: the caller applies the edits, as one
/// command with its own.
pub fn follow_change(
    workspace: &Workspace,
    scan: &ReferenceScan,
    set: &[FileId],
    new_uid: &str,
    share: bool,
    pick: Option<&dyn Fn(&ReferenceHit) -> bool>,
) -> Vec<Edit> {
    let kept = scan.kept_by(set);
    if !kept.is_empty() && !share {
        return Vec::new();
    }
    let new_uid = new_uid.trim_matches(|c| c == '\0' || c == ' ');
    let own = ElementPath::top(scan.kind.own_tag());
    let mut edits: Vec<Edit> = kept
        .into_iter()
        .map(|file| Edit::set_value(file, own.clone(), new_uid))
        .collect();
    edits.extend(rewrite_references(workspace, scan, new_uid, pick));
    edits
}

/// One object of the workspace: an image series, or one RT object.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ObjectId {
    /// Every open file of one series that is not an RT object: CT, MR, PET,
    /// NM, and any other class.
    Series(SeriesKey),
    /// One RT Structure Set, Plan, Ion Plan, Dose or Registration.
    File(FileId),
}

/// The object `open` belongs to: itself when [`rt::kind`] gives it a kind,
/// otherwise its series.
pub fn object_of(open: &OpenFile) -> ObjectId {
    match rt::kind(&open.file) {
        Some(_) => ObjectId::File(open.id),
        None => ObjectId::Series(series_key(&open.file)),
    }
}

/// A target that no open file has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingTarget {
    /// What it is.
    pub kind: TargetKind,
    /// Its UID.
    pub uid: String,
    /// The Referenced SOP Class UID given with it, when there was one.
    pub class: Option<String>,
}

/// An object with at least one broken reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokenObject {
    /// The object.
    pub object: ObjectId,
    /// What it points at that is not open, once each. Never empty.
    pub missing: Vec<MissingTarget>,
}

/// The broken objects of `references`, each file's references in load
/// order: see [`ReferenceIndex::broken`].
fn broken_of(references: &[(&OpenFile, Vec<ResolvedReference>)]) -> Vec<BrokenObject> {
    // Every object, in the order of its first file, with what it misses.
    let mut objects: Vec<BrokenObject> = Vec::new();
    let mut place: HashMap<ObjectId, usize> = HashMap::new();
    for (open, references) in references {
        let object = object_of(open);
        let index = *place.entry(object.clone()).or_insert_with(|| {
            objects.push(BrokenObject {
                object,
                missing: Vec::new(),
            });
            objects.len() - 1
        });
        let missing = &mut objects[index].missing;
        for reference in references {
            if reference.resolved != Resolved::Missing {
                continue;
            }
            match missing
                .iter_mut()
                .find(|m| m.kind == reference.kind && m.uid == reference.uid)
            {
                Some(known) => {
                    if known.class.is_none() {
                        known.class = reference.class.clone();
                    }
                }
                None => missing.push(MissingTarget {
                    kind: reference.kind,
                    uid: reference.uid.clone(),
                    class: reference.class.clone(),
                }),
            }
        }
    }
    objects.retain(|object| !object.missing.is_empty());
    objects
}

/// What a node of the graph is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// An image series, or the files of any other series that are not RT
    /// objects.
    ImageSeries {
        /// Its first file's Modality, as written.
        modality: String,
        /// How many open files it has.
        instances: usize,
    },
    /// An RT Structure Set.
    StructureSet,
    /// An RT Plan.
    Plan,
    /// An RT Ion Plan.
    IonPlan,
    /// An RT Dose.
    Dose,
    /// A Spatial Registration or Deformable Spatial Registration.
    Registration,
    /// A target that no open file has.
    Missing(MissingTarget),
}

impl NodeKind {
    fn of_rt(kind: RtKind) -> Self {
        match kind {
            RtKind::StructureSet => NodeKind::StructureSet,
            RtKind::Plan => NodeKind::Plan,
            RtKind::IonPlan => NodeKind::IonPlan,
            RtKind::Dose => NodeKind::Dose,
            RtKind::Registration => NodeKind::Registration,
        }
    }
}

/// What shows for a value that is absent.
pub const NO_VALUE: &str = "—";

/// One node of the reference graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphNode {
    /// The object; `None` for a missing target.
    pub object: Option<ObjectId>,
    /// What it is.
    pub kind: NodeKind,
    /// Its files, in load order; none for a missing target.
    pub files: Vec<FileId>,
    /// For an RT object, its line under the title: an RT Structure Set's
    /// structure count, a plan's RT Plan Label, a dose's Dose Summation
    /// Type in words, each [`NO_VALUE`] when absent. Empty otherwise.
    pub detail: String,
    /// For a registration, the Frame of Reference UID of each item of its
    /// Registration Sequence (0070,0308), in order. Empty otherwise.
    pub registered: Vec<String>,
    /// Its Frame of Reference: see [`ReferenceIndex::frame_of_reference`].
    /// An image series has its first file's. A missing target has the
    /// Frame of Reference of the object that references it, so it is
    /// drawn in that object's group.
    pub frame_of_reference: Option<String>,
    /// Its patient, as the patient tree keys it ([`PatientKey::of`]): its
    /// first file's. A missing target has the patient of the object that
    /// references it.
    pub patient: PatientKey,
    /// Whether it holds a broken reference.
    pub broken: bool,
}

/// One arrow: from the node that holds the reference to the node it
/// points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Edge {
    /// The referencing node's index.
    pub from: usize,
    /// The referenced node's index.
    pub to: usize,
    /// Whether it points at a missing target.
    pub broken: bool,
}

/// The objects of one patient that share one Frame of Reference, or that
/// have none, and the missing targets they reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameGroup {
    /// The patient.
    pub patient: PatientKey,
    /// The Frame of Reference UID; `None` for the nodes without one.
    pub uid: Option<String>,
    /// The indices of its objects' nodes, in node order.
    pub nodes: Vec<usize>,
    /// The indices of the missing targets its objects reference, in node
    /// order. Each is drawn in this group, beside what references it.
    pub missing: Vec<usize>,
}

/// The reference graph (5.4): one node per object and per missing target,
/// an arrow per reference, deduplicated, and the objects grouped by patient
/// and Frame of Reference.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReferenceGraph {
    /// The objects, in the order of their first file in load order, then
    /// the missing targets in the order first met. A missing target is one
    /// node per patient and Frame of Reference that references it, so it
    /// is never shared between two patients or two groups.
    pub nodes: Vec<GraphNode>,
    /// The arrows, once per pair of nodes, never from a node to itself.
    /// An arrow between two patients' objects is here too, for the agent
    /// tool; the graph draws only [`ReferenceGraph::edges_within_patients`].
    pub edges: Vec<Edge>,
    /// The objects by patient and Frame of Reference, the patients in the
    /// order of their first node; within a patient, in the order of each
    /// group's first node, the group without one last. Two patients never
    /// share a group, even when their files share a Frame of Reference
    /// UID.
    pub groups: Vec<FrameGroup>,
    /// The objects with a broken reference, as [`ReferenceIndex::broken`]
    /// gives them.
    pub broken: Vec<BrokenObject>,
}

impl ReferenceGraph {
    /// The graph of `workspace`'s open files, as they are now.
    pub fn build(workspace: &Workspace) -> Self {
        let index = ReferenceIndex::build(workspace);
        let mut graph = ReferenceGraph::default();
        let mut node_of: HashMap<ObjectId, usize> = HashMap::new();
        let mut node_of_file: HashMap<FileId, usize> = HashMap::new();

        // The objects, in load order.
        for open in workspace.files() {
            let object = object_of(open);
            let node = match node_of.get(&object) {
                Some(&node) => {
                    graph.nodes[node].files.push(open.id);
                    if let NodeKind::ImageSeries { instances, .. } = &mut graph.nodes[node].kind {
                        *instances += 1;
                    }
                    node
                }
                None => {
                    graph.nodes.push(object_node(&index, open, object.clone()));
                    node_of.insert(object, graph.nodes.len() - 1);
                    graph.nodes.len() - 1
                }
            };
            node_of_file.insert(open.id, node);
        }

        // The arrows, and a node for each missing target.
        let references: Vec<_> = workspace
            .files()
            .iter()
            .map(|open| (open, index.references_of(workspace, open.id)))
            .collect();
        // One missing node per patient and Frame of Reference of the
        // referencing object, so its arrows stay in that object's group.
        type MissingKey = (PatientKey, Option<String>, TargetKind, String);
        let mut missing_of: HashMap<MissingKey, usize> = HashMap::new();
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        for (open, references) in &references {
            let from = node_of_file[&open.id];
            for reference in references {
                let targets = match &reference.resolved {
                    Resolved::Found(files) => files
                        .iter()
                        .filter_map(|file| node_of_file.get(file).copied())
                        .collect(),
                    Resolved::Missing => {
                        let key = (
                            graph.nodes[from].patient.clone(),
                            graph.nodes[from].frame_of_reference.clone(),
                            reference.kind,
                            reference.uid.clone(),
                        );
                        let (patient, frame) = (key.0.clone(), key.1.clone());
                        let node = *missing_of.entry(key).or_insert_with(|| {
                            graph.nodes.push(GraphNode {
                                object: None,
                                kind: NodeKind::Missing(MissingTarget {
                                    kind: reference.kind,
                                    uid: reference.uid.clone(),
                                    class: reference.class.clone(),
                                }),
                                files: Vec::new(),
                                detail: String::new(),
                                registered: Vec::new(),
                                frame_of_reference: frame,
                                patient,
                                broken: false,
                            });
                            graph.nodes.len() - 1
                        });
                        if let NodeKind::Missing(target) = &mut graph.nodes[node].kind
                            && target.class.is_none()
                        {
                            target.class = reference.class.clone();
                        }
                        graph.nodes[from].broken = true;
                        vec![node]
                    }
                };
                for to in targets {
                    if to != from && seen.insert((from, to)) {
                        graph.edges.push(Edge {
                            from,
                            to,
                            broken: reference.resolved == Resolved::Missing,
                        });
                    }
                }
            }
        }

        // The groups. The objects come before the missing targets, so each
        // missing target's group, its referencing object's, is there.
        let mut group_of: HashMap<(PatientKey, Option<String>), usize> = HashMap::new();
        let mut patients: Vec<PatientKey> = Vec::new();
        for (node, data) in graph.nodes.iter().enumerate() {
            let key = (data.patient.clone(), data.frame_of_reference.clone());
            if data.object.is_none() {
                if let Some(&group) = group_of.get(&key) {
                    graph.groups[group].missing.push(node);
                }
                continue;
            }
            if !patients.contains(&data.patient) {
                patients.push(data.patient.clone());
            }
            let group = *group_of.entry(key.clone()).or_insert_with(|| {
                graph.groups.push(FrameGroup {
                    patient: key.0,
                    uid: key.1,
                    nodes: Vec::new(),
                    missing: Vec::new(),
                });
                graph.groups.len() - 1
            });
            graph.groups[group].nodes.push(node);
        }
        // By patient, and within each, the group without a Frame of
        // Reference last.
        graph.groups.sort_by_key(|group| {
            let patient = patients.iter().position(|p| *p == group.patient);
            (patient, group.uid.is_none())
        });

        graph.broken = broken_of(&references);
        graph
    }

    /// The number of broken references: one per missing target of each
    /// referencing object.
    pub fn broken_count(&self) -> usize {
        self.broken.iter().map(|object| object.missing.len()).sum()
    }

    /// The number of broken references of `patient`'s objects, counted as
    /// [`Self::broken_count`] counts them. The counts of every patient add
    /// up to it.
    pub fn broken_count_of(&self, patient: &PatientKey) -> usize {
        self.broken
            .iter()
            .filter(|object| {
                self.node_of(&object.object)
                    .is_some_and(|node| self.nodes[node].patient == *patient)
            })
            .map(|object| object.missing.len())
            .sum()
    }

    /// The arrows the graph draws: those between two nodes of one patient.
    /// A reference from one patient's file to another's is left out, so no
    /// arrow leaves its patient's section; Tools › Check References… and
    /// the agent tool still see it in [`Self::edges`].
    pub fn edges_within_patients(&self) -> impl Iterator<Item = &Edge> {
        self.edges
            .iter()
            .filter(|edge| self.nodes[edge.from].patient == self.nodes[edge.to].patient)
    }

    /// The patients of the graph's nodes, in the order of their first
    /// group.
    pub fn patients(&self) -> Vec<&PatientKey> {
        let mut patients: Vec<&PatientKey> = Vec::new();
        for group in &self.groups {
            if !patients.contains(&&group.patient) {
                patients.push(&group.patient);
            }
        }
        patients
    }

    /// The node of `object`.
    pub fn node_of(&self, object: &ObjectId) -> Option<usize> {
        self.nodes
            .iter()
            .position(|node| node.object.as_ref() == Some(object))
    }

    /// The node `file` is in.
    pub fn node_of_file(&self, file: FileId) -> Option<usize> {
        self.nodes
            .iter()
            .position(|node| node.files.contains(&file))
    }
}

/// The node of `object`, whose first file is `open`.
fn object_node(index: &ReferenceIndex, open: &OpenFile, object: ObjectId) -> GraphNode {
    let file = &open.file;
    let kind = match rt::kind(file) {
        Some(kind) => NodeKind::of_rt(kind),
        None => NodeKind::ImageSeries {
            modality: plain(&file.body, MODALITY).unwrap_or_default(),
            instances: 1,
        },
    };
    let charset = charset_of(file);
    let detail = match kind {
        NodeKind::StructureSet => count_text(
            rt::structures::structures(file).structures.len(),
            "structure",
            "structures",
        ),
        NodeKind::Plan | NodeKind::IonPlan => rt::text_value(&file.body, RT_PLAN_LABEL, &charset)
            .unwrap_or_else(|| NO_VALUE.to_owned()),
        NodeKind::Dose => plain(&file.body, DOSE_SUMMATION_TYPE)
            .filter(|value| !value.is_empty())
            .map_or_else(|| NO_VALUE.to_owned(), |value| summation_words(&value)),
        _ => String::new(),
    };
    let registered = if kind == NodeKind::Registration {
        rt::top_items(file, REGISTRATION_SEQUENCE)
            .iter()
            .filter_map(|(_, item)| plain(&item.data_set, FRAME_OF_REFERENCE_UID))
            .filter(|uid| !uid.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    GraphNode {
        object: Some(object),
        kind,
        files: vec![open.id],
        detail,
        registered,
        frame_of_reference: index.frame_of_reference(file),
        patient: PatientKey::of(file, &charset),
        broken: false,
    }
}

/// A Dose Summation Type (3004,000A) in words: *Plan dose* for `PLAN`,
/// *Multi-plan dose* for `MULTI_PLAN`, and so on; a term this app does not
/// know as written.
pub fn summation_words(value: &str) -> String {
    let words = match value {
        "PLAN" => "Plan dose",
        "MULTI_PLAN" => "Multi-plan dose",
        "PLAN_OVERVIEW" => "Plan overview dose",
        "FRACTION" => "Fraction dose",
        "BEAM" => "Beam dose",
        "BRACHY" => "Brachy dose",
        "FRACTION_SESSION" => "Fraction session dose",
        "BEAM_SESSION" => "Beam session dose",
        "BRACHY_SESSION" => "Brachy session dose",
        "CONTROL_POINT" => "Control point dose",
        "RECORD" => "Record dose",
        other => return other.to_owned(),
    };
    words.to_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::{CommandKind, Edit, Source};
    use crate::open::{LoadBatch, Loaded};
    use crate::rt::tests::file_of;
    use crate::tags::path::tests::{sq, text};
    use crate::workspace::Location;
    use sigiledit_dicom::{ElementPath, PathStep};
    use std::path::PathBuf;

    const CT: &str = "1.2.840.10008.5.1.4.1.1.2";
    const MR: &str = "1.2.840.10008.5.1.4.1.1.4";
    const RTSTRUCT: &str = "1.2.840.10008.5.1.4.1.1.481.3";
    const RTPLAN: &str = "1.2.840.10008.5.1.4.1.1.481.5";
    const RTDOSE: &str = "1.2.840.10008.5.1.4.1.1.481.2";
    const REG: &str = "1.2.840.10008.5.1.4.1.1.66.1";

    /// A UI element.
    fn ui(tag: u32, uid: &str) -> Element {
        text(tag, b"UI", uid.as_bytes())
    }

    /// The elements every test file has: its class, instance, series,
    /// study and patient, and Modality.
    fn common(class: &str, sop: &str, series: &str, modality: &str) -> Vec<Element> {
        vec![
            ui(SOP_CLASS_UID, class),
            ui(SOP_INSTANCE_UID, sop),
            text(MODALITY, b"CS", modality.as_bytes()),
            text(0x0010_0020, b"LO", b"PID"),
            ui(0x0020_000D, "1.9"),
            ui(SERIES_INSTANCE_UID, series),
        ]
    }

    /// A CT slice of `series` on Frame of Reference `frame`.
    fn ct(sop: &str, series: &str, frame: &str) -> DicomFile {
        let mut elements = common(CT, sop, series, "CT");
        elements.push(ui(FRAME_OF_REFERENCE_UID, frame));
        file_of(elements)
    }

    /// A SOP Instance reference item: class and instance.
    fn sop_item(class: &str, sop: &str) -> Vec<Element> {
        vec![ui(REFERENCED_SOP_CLASS_UID, class), ui(0x0008_1155, sop)]
    }

    /// A structure set on Frame of Reference `frame`, referencing `series`
    /// and its `slices` through Referenced Frame of Reference › RT
    /// Referenced Study › RT Referenced Series › Contour Image, with one
    /// ROI.
    fn rtstruct(sop: &str, frame: &str, series: &str, slices: &[&str]) -> DicomFile {
        let mut elements = common(RTSTRUCT, sop, "2.1", "RTSTRUCT");
        let images = slices.iter().map(|slice| sop_item(CT, slice)).collect();
        let mut study = sop_item("1.2.840.10008.3.1.2.3.1", "1.9");
        study.push(sq(
            0x3006_0014,
            vec![vec![
                ui(SERIES_INSTANCE_UID, series),
                sq(0x3006_0016, images),
            ]],
        ));
        elements.push(sq(
            0x3006_0010,
            vec![vec![
                ui(FRAME_OF_REFERENCE_UID, frame),
                sq(0x3006_0012, vec![study]),
            ]],
        ));
        elements.push(sq(
            0x3006_0020,
            vec![vec![text(0x3006_0022, b"IS", b"1"), ui(0x3006_0024, frame)]],
        ));
        file_of(elements)
    }

    /// A plan with RT Plan Label `label`, referencing `structure_sets`.
    fn rtplan(sop: &str, label: &str, structure_sets: &[&str]) -> DicomFile {
        let mut elements = common(RTPLAN, sop, "3.1", "RTPLAN");
        elements.push(text(RT_PLAN_LABEL, b"SH", label.as_bytes()));
        elements.push(sq(
            0x300C_0060,
            structure_sets
                .iter()
                .map(|set| sop_item(RTSTRUCT, set))
                .collect(),
        ));
        file_of(elements)
    }

    /// A plan dose of `plan` on Frame of Reference `frame`.
    fn rtdose(sop: &str, frame: &str, plan: &str) -> DicomFile {
        let mut elements = common(RTDOSE, sop, "4.1", "RTDOSE");
        elements.push(ui(FRAME_OF_REFERENCE_UID, frame));
        elements.push(text(DOSE_SUMMATION_TYPE, b"CS", b"PLAN"));
        elements.push(sq(0x300C_0002, vec![sop_item(RTPLAN, plan)]));
        file_of(elements)
    }

    /// A workspace of `files`, in order.
    pub(crate) fn workspace(files: Vec<DicomFile>) -> Workspace {
        let mut workspace = Workspace::new();
        add(&mut workspace, files);
        workspace
    }

    pub(crate) fn add(workspace: &mut Workspace, files: Vec<DicomFile>) {
        let start = workspace.files().len();
        workspace.add(LoadBatch {
            loaded: files
                .into_iter()
                .enumerate()
                .map(|(index, file)| Loaded {
                    location: Location::Disk(PathBuf::from(format!("/f/{}.dcm", start + index))),
                    file,
                    bytes: None,
                    stamp: None,
                })
                .collect(),
            skipped: Vec::new(),
            root: PathBuf::from("/f"),
            dicomdirs: Vec::new(),
        });
    }

    fn id(workspace: &Workspace, index: usize) -> FileId {
        workspace.files()[index].id
    }

    /// The patient: two CT slices of one series, a structure set on them, a
    /// plan on it and a dose of the plan.
    fn patient() -> Workspace {
        workspace(vec![
            ct("1.1", "1.0", "9.1"),
            ct("1.2", "1.0", "9.1"),
            rtstruct("2.2", "9.1", "1.0", &["1.1", "1.2"]),
            rtplan("3.2", "PLAN_A", &["2.2"]),
            rtdose("4.2", "9.1", "3.2"),
        ])
    }

    fn uids(references: &[ResolvedReference]) -> Vec<(TargetKind, &str)> {
        references
            .iter()
            .map(|r| (r.kind, r.uid.as_str()))
            .collect()
    }

    #[test]
    fn a_path_is_walked_through_nested_sequences_and_every_item() {
        let ws = patient();
        let index = ReferenceIndex::build(&ws);
        let references = index.references_of(&ws, id(&ws, 2));
        // The series and both slices, three items deep; the Study reference
        // and the Frame of Reference rows give nothing.
        assert_eq!(
            uids(&references),
            [
                (TargetKind::Series, "1.0"),
                (TargetKind::SopInstance, "1.1"),
                (TargetKind::SopInstance, "1.2"),
            ]
        );
        // Each points at its element, in its item.
        let second = &references[2];
        assert_eq!(
            second.path.tag_path(),
            [
                0x3006_0010,
                0x3006_0012,
                0x3006_0014,
                0x3006_0016,
                0x0008_1155
            ]
        );
        assert_eq!(second.path.levels[3].item, Some(1));
        let element = second.path.element(&ws.files()[2].file).unwrap();
        assert_eq!(element.tag, 0x0008_1155);
        assert_eq!(second.class.as_deref(), Some(CT));
        assert_eq!(second.row.keyword, "ReferencedSOPInstanceUID");
        assert_eq!(references[0].class, None);
        assert_eq!(
            references[0].resolved,
            Resolved::Found(vec![id(&ws, 0), id(&ws, 1)])
        );
        assert_eq!(references[1].resolved, Resolved::Found(vec![id(&ws, 0)]));
    }

    #[test]
    fn every_value_of_a_multi_valued_leaf_counts_and_empty_ones_do_not() {
        // A Referenced SOP Instance UID holding two values, then an empty
        // one, then an absent sequence item content.
        let mut elements = common(RTPLAN, "3.2", "3.1", "RTPLAN");
        elements.push(sq(
            0x300C_0060,
            vec![
                vec![ui(0x0008_1155, "2.2\\2.3")],
                vec![ui(0x0008_1155, "")],
                vec![],
            ],
        ));
        let ws = workspace(vec![file_of(elements)]);
        let index = ReferenceIndex::build(&ws);
        let references = index.references_of(&ws, id(&ws, 0));
        assert_eq!(
            uids(&references),
            [
                (TargetKind::SopInstance, "2.2"),
                (TargetKind::SopInstance, "2.3")
            ]
        );
        assert!(references.iter().all(|r| r.resolved == Resolved::Missing));
        // No sequence at all gives nothing.
        let ws = workspace(vec![rtplan("3.2", "P", &[])]);
        let index = ReferenceIndex::build(&ws);
        assert!(index.references_of(&ws, id(&ws, 0)).is_empty());
    }

    #[test]
    fn a_uid_that_several_files_share_resolves_to_all_of_them() {
        let ws = workspace(vec![
            rtstruct("2.2", "9.1", "1.0", &[]),
            rtstruct("2.2", "9.1", "1.0", &[]),
            rtplan("3.2", "P", &["2.2"]),
        ]);
        let index = ReferenceIndex::build(&ws);
        let references = index.references_of(&ws, id(&ws, 2));
        assert_eq!(
            references[0].resolved,
            Resolved::Found(vec![id(&ws, 0), id(&ws, 1)])
        );
    }

    #[test]
    fn study_and_frame_of_reference_rows_are_not_followed() {
        let ws = patient();
        let index = ReferenceIndex::build(&ws);
        let rows: Vec<_> = index
            .references_of(&ws, id(&ws, 2))
            .iter()
            .map(|r| r.row.target)
            .collect();
        assert!(
            rows.iter()
                .all(|t| matches!(t, ReferenceTarget::SopInstance | ReferenceTarget::Series))
        );
        // A registration whose items hold only Frames of Reference has none.
        let mut elements = common(REG, "5.2", "5.1", "REG");
        elements.push(sq(
            REGISTRATION_SEQUENCE,
            vec![vec![ui(FRAME_OF_REFERENCE_UID, "9.1")]],
        ));
        let ws = workspace(vec![file_of(elements)]);
        let index = ReferenceIndex::build(&ws);
        assert!(index.references_of(&ws, id(&ws, 0)).is_empty());
    }

    #[test]
    fn a_file_of_an_unknown_class_or_none_has_no_references() {
        let mut unknown = rtplan("3.2", "P", &["2.2"]);
        unknown.body.elements[0] = ui(SOP_CLASS_UID, "1.2.3.4");
        let mut none = rtplan("3.3", "P", &["2.2"]);
        none.body.elements.remove(0);
        let ws = workspace(vec![unknown, none]);
        let index = ReferenceIndex::build(&ws);
        assert!(index.references_of(&ws, id(&ws, 0)).is_empty());
        assert!(index.references_of(&ws, id(&ws, 1)).is_empty());
        assert!(index.broken(&ws).is_empty());
    }

    #[test]
    fn a_pending_edit_to_a_referenced_uid_breaks_the_reference_and_undo_mends_it() {
        let mut ws = patient();
        let plan = id(&ws, 3);
        let set = id(&ws, 2);
        ws.apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                set,
                ElementPath::top(SOP_INSTANCE_UID),
                "2.99",
            )],
            Source::User,
        )
        .unwrap();
        let index = ReferenceIndex::build(&ws);
        assert_eq!(
            index.references_of(&ws, plan)[0].resolved,
            Resolved::Missing
        );
        let graph = ReferenceGraph::build(&ws);
        assert_eq!(graph.broken_count(), 1);

        ws.undo().unwrap();
        let index = ReferenceIndex::build(&ws);
        assert_eq!(
            index.references_of(&ws, plan)[0].resolved,
            Resolved::Found(vec![set])
        );
        assert_eq!(ReferenceGraph::build(&ws).broken_count(), 0);

        // An edit inside the referencing item counts too.
        ws.apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                plan,
                ElementPath::nested(
                    vec![PathStep {
                        sequence: 0x300C_0060,
                        item: 0,
                    }],
                    0x0008_1155,
                ),
                "2.98",
            )],
            Source::User,
        )
        .unwrap();
        let index = ReferenceIndex::build(&ws);
        let reference = &index.references_of(&ws, plan)[0];
        assert_eq!(
            (reference.uid.as_str(), &reference.resolved),
            ("2.98", &Resolved::Missing)
        );
    }

    #[test]
    fn the_frame_of_reference_is_the_top_level_one_then_a_map_row_then_none() {
        let ws = patient();
        let index = ReferenceIndex::build(&ws);
        let files = ws.files();
        // Top level.
        assert_eq!(
            index.frame_of_reference(&files[0].file).as_deref(),
            Some("9.1")
        );
        // The structure set's Referenced Frame of Reference item.
        assert_eq!(
            index.frame_of_reference(&files[2].file).as_deref(),
            Some("9.1")
        );
        // The plan has neither.
        assert_eq!(index.frame_of_reference(&files[3].file), None);
        // The top level wins over a map row.
        let mut set = rtstruct("2.3", "9.1", "1.0", &[]);
        set.body.elements.push(ui(FRAME_OF_REFERENCE_UID, "9.2"));
        let ws = workspace(vec![set]);
        let index = ReferenceIndex::build(&ws);
        assert_eq!(
            index.frame_of_reference(&ws.files()[0].file).as_deref(),
            Some("9.2")
        );
    }

    #[test]
    fn the_graph_has_a_node_per_image_series_and_per_rt_object() {
        let mut files = vec![
            ct("1.1", "1.0", "9.1"),
            ct("1.2", "1.0", "9.1"),
            ct("1.3", "1.5", "9.3"),
        ];
        files.extend([
            rtstruct("2.2", "9.1", "1.0", &["1.1", "1.2"]),
            rtplan("3.2", "PLAN_A", &["2.2"]),
            rtdose("4.2", "9.1", "3.2"),
        ]);
        let ws = workspace(files);
        let graph = ReferenceGraph::build(&ws);
        let kinds: Vec<_> = graph.nodes.iter().map(|n| n.kind.clone()).collect();
        let series = |instances| NodeKind::ImageSeries {
            modality: "CT".to_owned(),
            instances,
        };
        assert_eq!(
            kinds,
            [
                series(2),
                series(1),
                NodeKind::StructureSet,
                NodeKind::Plan,
                NodeKind::Dose
            ]
        );
        assert_eq!(graph.nodes[0].files, [id(&ws, 0), id(&ws, 1)]);
        assert_eq!(
            graph.nodes[0].object,
            Some(ObjectId::Series(series_key(&ws.files()[0].file)))
        );
        assert_eq!(graph.nodes[2].object, Some(ObjectId::File(id(&ws, 3))));
        assert_eq!(graph.nodes[2].detail, "1 structure");
        assert_eq!(graph.nodes[3].detail, "PLAN_A");
        assert_eq!(graph.nodes[4].detail, "Plan dose");
        // Arrows: structure set → CT series (once, from the series and two
        // slices), plan → structure set, dose → plan.
        assert_eq!(
            graph.edges,
            [
                Edge {
                    from: 2,
                    to: 0,
                    broken: false
                },
                Edge {
                    from: 3,
                    to: 2,
                    broken: false
                },
                Edge {
                    from: 4,
                    to: 3,
                    broken: false
                },
            ]
        );
        // Groups: 9.1 (CT, structure set, dose), 9.3 (the other CT), then
        // the plan with none.
        let groups: Vec<_> = graph
            .groups
            .iter()
            .map(|g| (g.uid.as_deref(), g.nodes.clone()))
            .collect();
        assert_eq!(
            groups,
            [
                (Some("9.1"), vec![0, 2, 4]),
                (Some("9.3"), vec![1]),
                (None, vec![3]),
            ]
        );
        assert_eq!(graph.broken_count(), 0);
        assert!(graph.nodes.iter().all(|n| !n.broken));
        assert_eq!(graph.node_of_file(id(&ws, 1)), Some(0));
    }

    #[test]
    fn a_reference_within_a_series_draws_no_arrow() {
        // A CT slice referencing another slice of its own series, through
        // Referenced Image Sequence.
        let mut first = ct("1.1", "1.0", "9.1");
        first
            .body
            .elements
            .push(sq(0x0008_1140, vec![sop_item(CT, "1.2")]));
        let ws = workspace(vec![first, ct("1.2", "1.0", "9.1")]);
        let graph = ReferenceGraph::build(&ws);
        assert_eq!(graph.nodes.len(), 1);
        assert!(graph.edges.is_empty());
    }

    #[test]
    fn a_missing_target_is_one_node_shared_by_every_object_that_references_it() {
        let ws = workspace(vec![
            rtplan("3.2", "A", &["2.2"]),
            rtplan("3.3", "B", &["2.2", "2.2"]),
            rtdose("4.2", "9.1", "3.4"),
        ]);
        let graph = ReferenceGraph::build(&ws);
        assert_eq!(graph.nodes.len(), 5);
        let missing: Vec<_> = graph.nodes[3..].iter().map(|n| n.kind.clone()).collect();
        assert_eq!(
            missing,
            [
                NodeKind::Missing(MissingTarget {
                    kind: TargetKind::SopInstance,
                    uid: "2.2".to_owned(),
                    class: Some(RTSTRUCT.to_owned()),
                }),
                NodeKind::Missing(MissingTarget {
                    kind: TargetKind::SopInstance,
                    uid: "3.4".to_owned(),
                    class: Some(RTPLAN.to_owned()),
                }),
            ]
        );
        assert_eq!(
            graph.edges,
            [
                Edge {
                    from: 0,
                    to: 3,
                    broken: true
                },
                Edge {
                    from: 1,
                    to: 3,
                    broken: true
                },
                Edge {
                    from: 2,
                    to: 4,
                    broken: true
                },
            ]
        );
        assert!(graph.nodes[..3].iter().all(|n| n.broken));
        assert!(
            graph.nodes[3..]
                .iter()
                .all(|n| !n.broken && n.object.is_none())
        );
        // Missing targets are no group's objects: each is drawn in the
        // group of what references it, the plans' with no Frame of
        // Reference, the dose's on 9.1, and has its patient and frame.
        assert!(graph.groups.iter().all(|g| g.nodes.iter().all(|&n| n < 3)));
        let groups: Vec<_> = graph
            .groups
            .iter()
            .map(|g| (g.uid.as_deref(), g.nodes.clone(), g.missing.clone()))
            .collect();
        assert_eq!(
            groups,
            [(Some("9.1"), vec![2], vec![4]), (None, vec![0, 1], vec![3])]
        );
        assert_eq!(graph.nodes[4].frame_of_reference.as_deref(), Some("9.1"));
        assert_eq!(graph.nodes[3].frame_of_reference, None);
        assert!(
            graph
                .nodes
                .iter()
                .all(|n| n.patient == graph.nodes[0].patient)
        );
        // One per missing target of each object: the second plan's twice
        // listed target counts once.
        assert_eq!(graph.broken_count(), 3);
    }

    /// `file` with Patient ID `id`.
    fn of_patient(mut file: DicomFile, id: &str) -> DicomFile {
        for element in &mut file.body.elements {
            if element.tag == 0x0010_0020 {
                *element = text(0x0010_0020, b"LO", id.as_bytes());
            }
        }
        file
    }

    fn patient_key(id: &str) -> PatientKey {
        PatientKey::from_parts(id.to_owned(), String::new())
    }

    // Bug 1058: two patients whose files share a Frame of Reference UID,
    // as copied or de-identified data often do, keep a group each, and a
    // UID both reference but neither has is a missing target in each.
    #[test]
    fn two_patients_never_share_a_group_or_a_missing_target() {
        let ws = workspace(vec![
            of_patient(ct("1.1", "1.0", "9.1"), "A"),
            of_patient(rtdose("4.2", "9.1", "3.9"), "A"),
            of_patient(ct("1.2", "1.5", "9.1"), "B"),
            of_patient(rtdose("4.3", "9.1", "3.9"), "B"),
        ]);
        let graph = ReferenceGraph::build(&ws);
        let groups: Vec<_> = graph
            .groups
            .iter()
            .map(|g| {
                (
                    g.patient.clone(),
                    g.uid.as_deref(),
                    g.nodes.clone(),
                    g.missing.clone(),
                )
            })
            .collect();
        assert_eq!(
            groups,
            [
                (patient_key("A"), Some("9.1"), vec![0, 1], vec![4]),
                (patient_key("B"), Some("9.1"), vec![2, 3], vec![5]),
            ]
        );
        // The missing plan is drawn once in each patient.
        for (node, patient) in [(4, "A"), (5, "B")] {
            let missing = &graph.nodes[node];
            assert!(missing.object.is_none());
            assert_eq!(missing.patient, patient_key(patient));
            assert!(matches!(&missing.kind, NodeKind::Missing(t) if t.uid == "3.9"));
        }
        assert_eq!(graph.patients(), [&patient_key("A"), &patient_key("B")]);
        assert_eq!(graph.broken_count_of(&patient_key("A")), 1);
        assert_eq!(graph.broken_count_of(&patient_key("B")), 1);
        assert_eq!(graph.broken_count_of(&PatientKey::NoPatientId), 0);
        assert_eq!(graph.broken_count(), 2);
    }

    // Bug 1058: a UID missing from two Frame of Reference groups of one
    // patient is a missing target in each group, so no arrow leaves its
    // group.
    #[test]
    fn a_missing_target_of_two_groups_is_drawn_in_each() {
        let ws = workspace(vec![
            rtdose("4.2", "9.1", "3.9"),
            rtdose("4.3", "9.2", "3.9"),
            rtdose("4.4", "9.2", "3.9"),
        ]);
        let graph = ReferenceGraph::build(&ws);
        assert_eq!(graph.nodes.len(), 5);
        let groups: Vec<_> = graph
            .groups
            .iter()
            .map(|g| (g.uid.as_deref(), g.nodes.clone(), g.missing.clone()))
            .collect();
        assert_eq!(
            groups,
            [
                (Some("9.1"), vec![0], vec![3]),
                (Some("9.2"), vec![1, 2], vec![4])
            ]
        );
        let ends: Vec<_> = graph.edges.iter().map(|e| (e.from, e.to)).collect();
        assert_eq!(ends, [(0, 3), (1, 4), (2, 4)]);
    }

    // Bug 1058: a reference from one patient's file to another's is found,
    // so it is not broken, but the graph does not draw its arrow.
    #[test]
    fn an_arrow_between_two_patients_is_not_drawn() {
        let ws = workspace(vec![
            of_patient(rtplan("3.2", "P", &[]), "A"),
            of_patient(rtdose("4.2", "9.1", "3.2"), "B"),
            of_patient(rtdose("4.3", "9.1", "3.2"), "A"),
        ]);
        let graph = ReferenceGraph::build(&ws);
        let all: Vec<_> = graph.edges.iter().map(|e| (e.from, e.to)).collect();
        assert_eq!(all, [(1, 0), (2, 0)]);
        let drawn: Vec<_> = graph
            .edges_within_patients()
            .map(|e| (e.from, e.to))
            .collect();
        assert_eq!(drawn, [(2, 0)]);
        assert_eq!(graph.broken_count(), 0);
        // Patient A's groups come first, B's after, as each first appears;
        // within A, the plan's group without a Frame of Reference last.
        let groups: Vec<_> = graph
            .groups
            .iter()
            .map(|g| (g.patient.clone(), g.uid.as_deref(), g.nodes.clone()))
            .collect();
        assert_eq!(
            groups,
            [
                (patient_key("A"), Some("9.1"), vec![2]),
                (patient_key("A"), None, vec![0]),
                (patient_key("B"), Some("9.1"), vec![1]),
            ]
        );
    }

    #[test]
    fn broken_lists_each_object_once_in_load_order_with_its_missing_targets() {
        // Two slices of a series each reference a missing localizer; a
        // structure set references a missing series and missing slices.
        let mut first = ct("1.1", "1.0", "9.1");
        first
            .body
            .elements
            .push(sq(0x0008_1140, vec![sop_item(CT, "7.7")]));
        let mut second = ct("1.2", "1.0", "9.1");
        second.body.elements.push(sq(
            0x0008_1140,
            vec![sop_item(CT, "7.7"), sop_item(CT, "7.8")],
        ));
        let ws = workspace(vec![
            rtstruct("2.2", "9.1", "6.0", &["6.1", "6.2"]),
            first,
            rtplan("3.2", "P", &["2.2"]),
            second,
        ]);
        let index = ReferenceIndex::build(&ws);
        let broken = index.broken(&ws);
        let listed: Vec<_> = broken
            .iter()
            .map(|b| {
                (
                    b.object.clone(),
                    b.missing
                        .iter()
                        .map(|m| (m.kind, m.uid.as_str()))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                (
                    ObjectId::File(id(&ws, 0)),
                    vec![
                        (TargetKind::Series, "6.0"),
                        (TargetKind::SopInstance, "6.1"),
                        (TargetKind::SopInstance, "6.2"),
                    ]
                ),
                (
                    ObjectId::Series(series_key(&ws.files()[1].file)),
                    vec![
                        (TargetKind::SopInstance, "7.7"),
                        (TargetKind::SopInstance, "7.8")
                    ]
                ),
            ]
        );
        let graph = ReferenceGraph::build(&ws);
        assert_eq!(graph.broken, broken);
        assert_eq!(graph.broken_count(), 5);
    }

    #[test]
    fn a_registration_lists_its_frames_of_reference() {
        let mut elements = common(REG, "5.2", "5.1", "REG");
        elements.push(ui(FRAME_OF_REFERENCE_UID, "9.1"));
        elements.push(sq(
            REGISTRATION_SEQUENCE,
            vec![
                vec![ui(FRAME_OF_REFERENCE_UID, "9.1")],
                vec![ui(FRAME_OF_REFERENCE_UID, "9.2")],
            ],
        ));
        let mut mr = common(MR, "6.1", "6.0", "MR");
        mr.push(ui(FRAME_OF_REFERENCE_UID, "9.2"));
        let ws = workspace(vec![file_of(elements), file_of(mr)]);
        let graph = ReferenceGraph::build(&ws);
        assert_eq!(graph.nodes[0].kind, NodeKind::Registration);
        assert_eq!(graph.nodes[0].registered, ["9.1", "9.2"]);
        assert_eq!(graph.nodes[0].frame_of_reference.as_deref(), Some("9.1"));
        assert!(graph.edges.is_empty());
    }

    #[test]
    fn summation_types_read_as_words() {
        assert_eq!(summation_words("PLAN"), "Plan dose");
        assert_eq!(summation_words("BEAM"), "Beam dose");
        assert_eq!(summation_words("OTHER"), "OTHER");
        let mut dose = rtdose("4.2", "9.1", "3.2");
        dose.body.elements.retain(|e| e.tag != DOSE_SUMMATION_TYPE);
        let ws = workspace(vec![dose]);
        assert_eq!(ReferenceGraph::build(&ws).nodes[0].detail, NO_VALUE);
    }

    /// What `scan` found: each hit's file index in `ws` and the tags of
    /// its path.
    fn hits(ws: &Workspace, scan: &ReferenceScan) -> Vec<(usize, Vec<u32>, usize)> {
        scan.hits
            .iter()
            .map(|hit| {
                let index = ws.files().iter().position(|f| f.id == hit.file).unwrap();
                (index, hit.path.tag_path(), hit.value)
            })
            .collect()
    }

    // @req-6.4 @unit: a SOP Instance UID is referenced by the plan, and the
    // CT slices by the structure set's contour images, three items deep.
    #[test]
    fn a_sop_instance_scan_counts_references_and_files() {
        let ws = patient();
        let scan = scan_references(&ws, TargetKind::SopInstance, "2.2", Some(id(&ws, 2)));
        assert_eq!(hits(&ws, &scan), [(3, vec![0x300C_0060, 0x0008_1155], 0)]);
        assert_eq!((scan.references(), scan.files(), scan.sharing), (1, 1, 1));
        assert!(!scan.ambiguous());
        assert!(scan.enabled());
        assert_eq!(scan.left_unchanged(), 0);
        assert_eq!(scan.shared_note(), None);
        assert_eq!(
            scan.option_text(),
            "Also update 1 reference to the old UID in 1 other loaded file"
        );

        // Sequence-nested: a slice is referenced by a contour image item.
        let scan = scan_references(&ws, TargetKind::SopInstance, "1.2", Some(id(&ws, 1)));
        assert_eq!(
            hits(&ws, &scan),
            [(
                2,
                vec![
                    0x3006_0010,
                    0x3006_0012,
                    0x3006_0014,
                    0x3006_0016,
                    0x0008_1155
                ],
                0
            )]
        );
        assert_eq!(scan.hits[0].path.levels[3].item, Some(1));
    }

    // @req-6.4 @unit: Series, Study and Frame of Reference UIDs are found
    // in referencing elements only, never as another file's own UID.
    #[test]
    fn series_study_and_frame_of_reference_scans_find_references_only() {
        let ws = patient();
        let scan = scan_references(&ws, TargetKind::Series, "1.0", Some(id(&ws, 0)));
        assert_eq!(
            hits(&ws, &scan),
            [(
                2,
                vec![0x3006_0010, 0x3006_0012, 0x3006_0014, SERIES_INSTANCE_UID],
                0
            )]
        );
        // The other slice shares the series, which is not ambiguous.
        assert_eq!(scan.sharing, 2);
        assert!(!scan.ambiguous());
        assert_eq!((scan.references(), scan.files()), (1, 1));

        // Every file has Study Instance UID 1.9; only the structure set's
        // RT Referenced Study item references it.
        let scan = scan_references(&ws, TargetKind::Study, "1.9", Some(id(&ws, 0)));
        assert_eq!(
            hits(&ws, &scan),
            [(2, vec![0x3006_0010, 0x3006_0012, 0x0008_1155], 0)]
        );
        assert!(
            scan.hits
                .iter()
                .all(|hit| hit.path.tag_path() != [STUDY_INSTANCE_UID])
        );
        assert_eq!(scan.sharing, 5);
        assert!(!scan.ambiguous());

        // The structure set references its Frame of Reference twice; the
        // dose's and the other slice's own (0020,0052) are not references.
        let scan = scan_references(&ws, TargetKind::FrameOfReference, "9.1", Some(id(&ws, 0)));
        assert_eq!(
            hits(&ws, &scan),
            [
                (2, vec![0x3006_0010, FRAME_OF_REFERENCE_UID], 0),
                (2, vec![0x3006_0020, 0x3006_0024], 0),
            ]
        );
        assert_eq!((scan.references(), scan.files()), (2, 1));
        assert_eq!(
            scan.option_text(),
            "Also update 2 references to the old UID in 1 other loaded file"
        );
    }

    // @req-6.4 @unit: the edited file's own copy and its own references
    // are not counted; nothing referencing the UID gives 0 in 0, disabled.
    #[test]
    fn the_edited_file_is_left_out_and_no_references_read_zero_in_zero() {
        let ws = patient();
        // Only the structure set references Frame of Reference 9.1.
        let scan = scan_references(&ws, TargetKind::FrameOfReference, "9.1", Some(id(&ws, 2)));
        assert!(scan.hits.is_empty());
        // Nothing references the dose.
        let scan = scan_references(&ws, TargetKind::SopInstance, "4.2", Some(id(&ws, 4)));
        assert_eq!((scan.references(), scan.files()), (0, 0));
        assert!(!scan.enabled());
        assert_eq!(
            scan.option_text(),
            "Also update 0 references to the old UID in 0 other loaded files"
        );
        // Padding is not part of the UID; an empty one finds nothing.
        let scan = scan_references(&ws, TargetKind::SopInstance, "2.2\0", Some(id(&ws, 2)));
        assert_eq!(scan.references(), 1);
        assert!(
            scan_references(&ws, TargetKind::SopInstance, "", None)
                .hits
                .is_empty()
        );
        // Without an edited file, every file is scanned.
        let scan = scan_references(&ws, TargetKind::FrameOfReference, "9.1", None);
        assert_eq!(scan.references(), 2);
    }

    // @req-6.4 @req-6.5 @unit: a SOP Instance UID two loaded files share is
    // ambiguous: its references are found but left unchanged.
    #[test]
    fn references_to_a_shared_sop_instance_uid_are_left_unchanged() {
        let ws = workspace(vec![
            rtstruct("2.2", "9.1", "1.0", &[]),
            rtstruct("2.2", "9.1", "1.0", &[]),
            rtplan("3.2", "P", &["2.2", "2.2"]),
        ]);
        let scan = scan_references(&ws, TargetKind::SopInstance, "2.2", Some(id(&ws, 0)));
        assert_eq!(scan.sharing, 2);
        assert!(scan.ambiguous());
        assert_eq!(scan.hits.len(), 2);
        assert_eq!((scan.references(), scan.files()), (0, 0));
        assert_eq!(scan.left_unchanged(), 2);
        assert!(!scan.enabled());
        assert_eq!(
            scan.shared_note().unwrap(),
            "2 loaded files share the old UID, so 2 references to it are left unchanged. Use \
             Tools › Regenerate UIDs… to pick the file each reference means."
        );
        assert!(shared_uid_note(3, 1).contains("1 reference to it is left unchanged"));
        assert!(rewrite_references(&ws, &scan, "2.9", None).is_empty());
        // A pick says which references mean the edited file.
        let first = scan.hits[0].clone();
        let pick = |hit: &ReferenceHit| *hit == first;
        let edits = rewrite_references(&ws, &scan, "2.9", Some(&pick));
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].path().steps[0].item, 0);
    }

    /// Every element of every file of `ws`, but those at `skip`, by file.
    fn all_but(ws: &Workspace, skip: &[(FileId, ElementPath)]) -> Vec<(FileId, DicomFile)> {
        ws.files()
            .iter()
            .map(|open| {
                let mut file = open.file.clone();
                for (_, path) in skip.iter().filter(|(f, _)| *f == open.id) {
                    file.restore_value(path, b"X\0".to_vec()).unwrap();
                }
                (open.id, file)
            })
            .collect()
    }

    // @req-6.4 @req-4.1 @unit: the rewrite replaces only the UID value in
    // each referencing element; every other byte stays.
    #[test]
    fn a_rewrite_changes_only_the_referencing_uid_values() {
        let mut ws = patient();
        let scan = scan_references(&ws, TargetKind::SopInstance, "1.1", Some(id(&ws, 0)));
        let edits = rewrite_references(&ws, &scan, "2.25.77", None);
        assert_eq!(edits.len(), 1);
        let Edit::SetValue {
            file, path, value, ..
        } = &edits[0]
        else {
            panic!("a value edit");
        };
        assert_eq!(*file, id(&ws, 2));
        assert_eq!(path.tag, 0x0008_1155);
        assert_eq!(path.steps.len(), 4);
        assert_eq!(value, b"2.25.77");
        let skip = [(*file, path.clone())];
        let before = all_but(&ws, &skip);
        ws.apply(CommandKind::SetValue, edits, Source::User)
            .unwrap();
        // Odd length: the file pads it with a NUL, as UI requires.
        let changed = crate::tags::path::element_at(&ws.files()[2].file, &skip[0].1).unwrap();
        assert_eq!(changed.value, Value::Bytes(b"2.25.77\0".to_vec()));
        assert_eq!(all_but(&ws, &skip), before);
    }

    // @req-6.4 @unit: a multi-valued element keeps its other values.
    #[test]
    fn a_rewrite_keeps_the_other_values_of_a_multi_valued_element() {
        let mut elements = common(RTPLAN, "3.2", "3.1", "RTPLAN");
        elements.push(sq(
            0x300C_0060,
            vec![vec![ui(0x0008_1155, "2.3\\2.2\\2.2")]],
        ));
        let ws = workspace(vec![rtstruct("2.2", "9.1", "1.0", &[]), file_of(elements)]);
        let scan = scan_references(&ws, TargetKind::SopInstance, "2.2", Some(id(&ws, 0)));
        assert_eq!(
            hits(&ws, &scan).iter().map(|h| h.2).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!((scan.references(), scan.files()), (2, 1));
        let edits = rewrite_references(&ws, &scan, "2.40", None);
        assert_eq!(edits.len(), 1);
        let Edit::SetValue { value, .. } = &edits[0] else {
            panic!("a value edit");
        };
        assert_eq!(value, b"2.3\\2.40\\2.40");
    }

    // @req-6.4 @unit: the Study and Frame of Reference rows the scan reads
    // stay out of the graph and the broken-reference check.
    #[test]
    fn study_and_frame_rows_are_never_broken_references() {
        // The structure set's Study and Frame of Reference are not loaded.
        let ws = workspace(vec![
            ct("1.1", "1.0", "9.7"),
            rtstruct("2.2", "9.1", "1.0", &["1.1"]),
        ]);
        let index = ReferenceIndex::build(&ws);
        assert!(index.broken(&ws).is_empty());
        let graph = ReferenceGraph::build(&ws);
        assert_eq!(graph.broken_count(), 0);
        assert_eq!(graph.edges.len(), 1);
        // The index resolves all four kinds by each file's own UID.
        assert_eq!(
            index.resolve(TargetKind::Study, "1.9"),
            Resolved::Found(vec![id(&ws, 0), id(&ws, 1)])
        );
        assert_eq!(
            index.resolve(TargetKind::FrameOfReference, "9.7"),
            Resolved::Found(vec![id(&ws, 0)])
        );
        assert_eq!(
            index.resolve(TargetKind::FrameOfReference, "9.1"),
            Resolved::Missing
        );
    }

    // @req-6.4 @req-6.5 @unit: a Frame of Reference other loaded files keep
    // counts no reference while the box is unticked, and every one once it
    // is ticked; a UID no other file holds counts every reference either
    // way.
    #[test]
    fn a_kept_uid_counts_no_reference_until_the_box_is_ticked() {
        let ws = patient();
        let (ct1, ct2) = (id(&ws, 0), id(&ws, 1));
        let scan = scan_references(&ws, TargetKind::FrameOfReference, "9.1", Some(ct1));
        assert!(scan.references() >= 1);
        assert!(scan.kept_by(&[ct1]).contains(&ct2));
        assert!(scan.kept(&[ct1], false));
        assert_eq!(scan.followed_references(&[ct1], false), 0);
        assert_eq!(scan.followed_files(&[ct1], false), 0);
        assert_eq!(scan.followed_option_text(&[ct1], false), option_text(0, 0));
        assert!(!scan.kept(&[ct1], true));
        assert_eq!(scan.followed_references(&[ct1], true), scan.references());
        assert_eq!(scan.followed_option_text(&[ct1], true), scan.option_text());
        // The whole frame changing leaves no other holder.
        let all: Vec<FileId> = scan.holders.clone();
        assert!(!scan.kept(&all, false));
        assert_eq!(scan.followed_references(&all, false), scan.references());
    }

    #[test]
    fn each_kind_names_its_own_uid() {
        for kind in TargetKind::ALL {
            assert_eq!(TargetKind::of_own_tag(kind.own_tag()), Some(kind));
        }
        assert_eq!(TargetKind::of_own_tag(0x0008_0016), None);
        assert_eq!(TargetKind::Study.uid_name(), "Study Instance UID");
        assert_eq!(
            option_text(3, 2),
            "Also update 3 references to the old UID in 2 other loaded files"
        );
    }

    #[test]
    fn an_empty_workspace_has_an_empty_graph() {
        let graph = ReferenceGraph::build(&Workspace::new());
        assert_eq!(graph, ReferenceGraph::default());
        assert_eq!(graph.broken_count(), 0);
    }

    // @req-6.5 @unit: the shared-UID box and note name the kind and count,
    // singular for 1.
    #[test]
    fn the_shared_uid_box_and_note_name_the_kind() {
        assert_eq!(
            share_option_text(TargetKind::FrameOfReference, 2),
            "Also give the 2 other loaded files with this Frame of Reference UID the new UID"
        );
        assert_eq!(
            share_option_text(TargetKind::Study, 1),
            "Also give the 1 other loaded file with this Study Instance UID the new UID"
        );
        assert_eq!(
            kept_uid_note(TargetKind::Series, 3, 1),
            "3 other loaded files keep the old Series Instance UID, so 1 reference to it is \
             left unchanged."
        );
        assert_eq!(
            kept_uid_note(TargetKind::FrameOfReference, 1, 2),
            "1 other loaded file keeps the old Frame of Reference UID, so 2 references to it \
             are left unchanged."
        );
    }
}
