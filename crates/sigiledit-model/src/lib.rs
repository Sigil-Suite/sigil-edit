// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The SigilEdit data model: the workspace of open files and the commands
//! that edit it.
//!
//! This is a core crate. It is usable on its own, outside SigilEdit, and
//! other crates reach it only through its public API. It does not depend on
//! the UI (Slint) or on any other SigilEdit crate's internals.
//!
//! - [`workspace`]: the [`Workspace`], the files open now, each known by its
//!   [`Location`] on disk or in a zip archive and loaded once.
//! - [`open`]: reading what the user opens (requirement 2.1): files,
//!   folders, zip archives and DICOMDIR, parsed header-first, with every
//!   file that does not open listed with its reason. Nothing is written to
//!   disk.
//! - [`text`]: an element's value as text for display, decoded in its
//!   file's Specific Character Set.
//! - [`tags`]: the tag tree (requirements 3.1, 3.2, 3.4 and 3.5), one
//!   file's elements as rows, sequences nested, values as text with large
//!   ones summarized, private elements named by user-supplied private
//!   dictionaries kept for the session; and the tag info card (3.8), what
//!   the bundled DICOM Standard says of one element at its place.
//! - [`tree`]: the patient tree (requirements 2.2, 2.4 and 2.7), the open
//!   files grouped Patient → Study → Series → Instance by Patient ID plus
//!   Issuer of Patient ID, with files that share a SOP Instance UID marked;
//!   and the rows on screen, which series are open, the selection and the
//!   workspace counts.
//! - [`find`]: Find in all files (requirement 3.7), every open file
//!   searched by tag number, keyword or value, the matches grouped by
//!   value, series or file, filtered, and exported as CSV.
//! - [`diff`](mod@diff): Compare files (requirement 3.6), two files, or one
//!   file before and after its pending edits, element by element, aligned
//!   by tag path, each row same, changed, added or removed.
//! - [`commands`]: the command layer (requirements 2.4, 4.3 and 12.2),
//!   the only way an open file changes. [`Workspace::apply`] applies
//!   [`Edit`]s as one [`Command`], recorded with its source, its changes,
//!   the patients it touches and its description, in one history for the
//!   workspace with undo, redo, discard and clear. The UI and the MCP bridge
//!   both call it. Nothing is written to disk.
//! - [`validate`]: a typed value checked against its VR and VM as the user
//!   types (requirements 4.1 and 8.4), with a hint or the reason it cannot
//!   be stored, and encoded as the file stores it.
//! - [`editing`]: whether a row of the tag tree can be edited in place or
//!   deleted, and the [`EditTarget`] that turns typed text into an
//!   [`Edit`].
//! - [`charset_switch`]: *Switch file to UTF-8 (ISO_IR 192)* (requirement
//!   8.5), one file's text values re-encoded in UTF-8 and (0008,0005) set,
//!   as one command.
//! - [`adding`]: adding standard and private elements (requirement 4.7) at
//!   the top level or in items at any depth: where an element goes, the
//!   bundled dictionary's matches for what the user typed, and the add as
//!   one command.
//! - [`missing`]: *Add missing attributes* (requirement 4.7), the Type 1
//!   and Type 2 attributes the modules require at the top level or in an
//!   item and the file lacks there, and the chosen ones added, empty or with
//!   a value, as one command.
//! - [`private_block`]: where a new private element goes, its Private
//!   Creator's block reserved when it has none, and the lowest free numbers.
//! - [`items`]: sequence items (requirement 4.2), an empty item added, one
//!   removed or moved up or down, at any depth, each as one command.
//! - [`paste`]: copy and paste (4.2, 4.7) of an element, a whole sequence or
//!   an item, within a file and between open files at any depth, into the
//!   app's own [`Clipboard`]: what a paste would do is checked first, with
//!   the cross-patient warning (2.5) it needs, and then applied as one
//!   command, exactly as copied.
//! - [`bulk`]: bulk edit (requirements 4.4 and 3.7), one value set in one
//!   element of every file of a selection, series, study or patient, or in
//!   the elements of selected Find results, each value checked as an
//!   in-place edit checks it, as one command.
//! - [`replace`]: find and replace (requirement 4.5), matched text replaced
//!   in values across every open file by Find's match options, previewed
//!   with its counts, as one command.
//! - [`patients`]: Merge patients, Split patient and Move files to patient
//!   (requirement 2.4), the explicit commands that change which patient a
//!   file belongs to: only Patient ID, Issuer of Patient ID, Patient's Name
//!   and Patient's Birth Date change, previewed by source patient, each as
//!   one command.
//! - [`recovery`]: recovering pending edits (requirement 9.7), the pending
//!   commands as a versioned [`RecoveryRecord`] for the app to autosave,
//!   holding the commands and their files' locations but never a copy of a
//!   file, and [`Workspace::restore`], which puts them back on the reopened
//!   files, leaving out, and listing, those whose files are missing, have
//!   changed or no longer match.
//! - [`reload`]: a file read again from disk, for the save (requirement
//!   9.1): [`Workspace::reload_file`] for *Reload and re-apply edits*, which
//!   puts the pending commands back on the new content and lists those that
//!   no longer fit, and [`Workspace::reload_saved`], which takes in a file
//!   just saved, its history untouched.
//! - [`edits`]: the [`EditSource`] the *edited* state and the files as on
//!   disk come from, for Find and Compare: the [`Workspace`] itself, or
//!   [`NoEdits`], which has none.
//! - [`rt`]: RT objects for the RT views (section 5): the [`RtKind`] of a
//!   file by its SOP Class UID, and an RT Structure Set's structures (5.1),
//!   each matched across its three ROI sequences, with its contour and
//!   slice counts; an RT Plan's scope (5.10), its beams and control points
//!   with the angles, cumulative MU, jaws and MLC in force at each (5.2),
//!   and the summary of an ion or brachytherapy plan; an RT Dose's grid
//!   geometry, Dose Grid Scaling and referenced plans, each found or
//!   missing (5.3). Read only, pending edits included.
//! - [`references`]: references between the open files (5.4, 6.3), the
//!   SOP Instance and Series references of the bundled reference map
//!   followed to the open files they point at or found broken, the
//!   objects with a broken reference, and the reference graph grouped by
//!   Frame of Reference; and the scan of every reference to one UID, of
//!   all four kinds, with the edits that follow a UID change to them
//!   (6.4). Read only, pending edits included.
//! - [`regenerate`]: regenerating the Study, Series, SOP Instance and
//!   Frame of Reference UIDs of a set of files (6.1, 6.5), with every
//!   reference to an old UID followed through [`references`]' scan and
//!   rewrite, as one command; callable without any dialog. [`uids`] makes
//!   the new UIDs, under the `2.25` root.
//! - [`compliance`]: the DICOM compliance checks (requirements 8.1 and
//!   13.0), every open file checked against the bundled DICOM Standard:
//!   required attributes by Type, coded 1C/2C conditions, VR, VM,
//!   enumerated values, references that must resolve and the Specific
//!   Character Set's terms, and the rules of the IHE-RO profiles selected
//!   (13.1), each rule passed, failed with its findings, or not checked.
//!   Read only, pending edits included; the checks only warn. Where a
//!   warning's fix is clear (13.2), its Fix, and "Fix all of this kind",
//!   each added to pending changes as one command.

pub mod adding;
pub mod bulk;
pub mod charset_switch;
pub mod commands;
pub mod compliance;
pub mod diff;
pub mod editing;
pub mod edits;
pub mod find;
pub mod items;
pub mod missing;
pub mod open;
pub mod paste;
pub mod patients;
pub mod private_block;
pub mod recovery;
pub mod references;
pub mod regenerate;
pub mod reload;
pub mod replace;
pub mod rt;
pub mod tags;
pub mod text;
pub mod tree;
pub mod uids;
pub mod validate;
pub mod workspace;

pub use adding::{AddError, AddTarget, ElementMatch, NotAddable, ReservedCreator};
pub use bulk::{BlockedValue, BulkError, BulkPlan, BulkScope, ElementChoice, resolve_element};
pub use charset_switch::SwitchError;
pub use commands::{ApplyError, Change, Command, CommandKind, Description, Edit, Line, Source};
pub use compliance::{
    Cache as ComplianceCache, CheckKind, CheckOptions, Filter as ReportFilter, Finding, Fix,
    FixAllPlan, FixError, Labels as ReportLabels, ObjectCount, Origin, Outcome, PROFILE_LABEL,
    Place, Profile, Report, ReportRow, Results, Rule, RuleId, RuleResult, Summary as ReportSummary,
    Verdict, apply_fix, apply_fix_all, check, check_cached, fix_all_plan, fix_for,
};
pub use diff::{ABSENT, Diff, DiffOptions, DiffRow, DiffSide, DiffStatus, diff, diff_edits};
pub use editing::{EditTarget, NotEditable, StageError, TRANSFER_SYNTAX_WARNING};
pub use edits::{EditSource, NoEdits};
pub use find::{FindError, FindQuery, FindResults, GroupBy};
pub use items::{ItemDirection, ItemError, ItemPlace};
pub use missing::{AddMissingError, MissingAttribute, MissingChoice, MissingList, RequiredType};
pub use open::{FileSource, FileStamp, LoadBatch, OpenSkipReason, Skipped, StdFs};
pub use paste::{
    Clipboard, Copied, CrossPatient, NotCopyable, PastePlace, PastePlan, PasteRefused,
};
pub use patients::{
    ElementChange, Identity, PatientCommand, PatientError, PatientPlan, SexDifference, SourceGroup,
    selection_patient,
};
pub use private_block::{PrivateSlot, PrivateSlotError, creator_block, private_slot};
pub use recovery::{
    NotRestored, NotRestoredReason, RECOVERY_VERSION, RecoveryError, RecoveryRecord,
    RecoverySummary, RestoreReport,
};
pub use references::{
    BrokenObject, Edge, FrameGroup, GraphNode, MissingTarget, NodeKind, ObjectId, ReferenceGraph,
    ReferenceHit, ReferenceIndex, ReferenceScan, Resolved, ResolvedReference, TargetKind,
    UNLOADED_FILES_NOTE, follow_change, kept_uid_note, object_of, option_text, rewrite_references,
    scan_references, share_option_text, shared_uid_note,
};
pub use regenerate::{DuplicatePicks, JoinedUids, SharedUid, UidKinds};
pub use reload::{ReloadError, ReloadReport};
pub use replace::{ReplaceError, ReplacePlan, ReplaceQuery, Replacer};
pub use rt::RtKind;
pub use rt::dose::{DoseGrid, PlanLink, ReferencedPlan, dose_grid, referenced_plans};
pub use rt::plan::{
    Beam, BeamPlan, ControlPoint, Held, PlanScope, PlanSummary, beams, scope, summary,
};
pub use rt::structures::{Structure, StructureSet, structures};
/// The parser's reasons, which [`OpenSkipReason::Parse`] carries.
pub use sigiledit_dicom::SkipReason;
/// Where an element is, by tag: what an [`Edit`] addresses.
pub use sigiledit_dicom::{ElementPath, PathStep};
pub use tags::{
    BINARY_SUMMARY_BYTES, Definitions, DictionaryError, NodePath, Part, PrivateDictionaries,
    PrivateDictionary, PrivateEntry, TagCard, TagExpansion, TagRow, TagRowKind, ValueContext,
    ValueKind, ValueText, value_text,
};
pub use tree::rows::{
    Expansion, OPEN_SERIES_MAX_INSTANCES, RowKey, RowKind, Selection, TreeRow, WorkspaceCounts,
};
pub use tree::{
    Duplicate, PatientKey, PatientTree, SeriesKey, build as build_tree, duplicate_sop_uids,
    series_key,
};
pub use uids::{fresh_uid, new_uid};
pub use workspace::{FileId, Location, OpenFile, OpenReport, Workspace};
