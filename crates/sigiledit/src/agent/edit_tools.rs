// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The agent's tag tools (12.4) and `request_save` (12.7).
//!
//! | Tool | The UI action it runs |
//! | --- | --- |
//! | `set_element` | Editing a value in place, Enter |
//! | `add_element` | Edit › Add Element…, or its *Private element…* view |
//! | `delete_element` | Edit › Delete Element |
//! | `add_sequence_item` | *Add item* on a sequence or one of its items |
//! | `remove_sequence_item` | *Remove item* |
//! | `bulk_edit` | Edit › Bulk Edit Selection… on the files given |
//! | `request_save` | File › Save, or *Write copies*, once the user approves |
//!
//! Each edit tool hands an [`EditOp`] to the UI thread
//! ([`AgentView::submit_edit`]), where the session runs the same workspace
//! operation the UI action runs, with the same checks, as one command from
//! [`sigiledit_model::Source::Agent`], named with the tool (12.2, 12.8). The
//! edit lands in pending changes: no tool writes to disk. A value the UI
//! would block is refused with the reason the UI shows; an agent never
//! writes against a warning. A UID is set alone, as *Edit a UID* stages it
//! with its option off: an agent's edit changes no reference (4.1).
//!
//! `request_save` waits, with no timeout, until the user answers the *Agent
//! asks to save* prompt: *Approve save* runs the app's one save, *Deny*
//! answers [`REJECTED`] and the edits stay pending. A save in place is
//! refused while a file it would write lies outside the agent folders
//! (12.10); copies go to the output folder.
//!
//! The RT and workflow tools ([`super::rt_tools`], 12.5, 12.6) hand their
//! edits to the UI thread the same way, as further [`EditOp`]s.
//!
//! Every value an edit echoes, old or new, goes through the read tools'
//! [`Envelope`]: marked as file content, cut at the limit and masked unless
//! the user unmasked for the session (12.11).

use std::sync::Arc;

use serde_json::{Map, Value, json};
use sigiledit_mcp::envelope::Envelope;
use sigiledit_mcp::{SessionContext, Tool, ToolRegistry};
use sigiledit_model::rt::angle::{Angle, ArcChoice};
use sigiledit_model::rt::mu::ScaleMode;
use sigiledit_model::tags::rows::tag_text;
use sigiledit_model::{Command, CommandKind, FileId, UidKinds, Workspace, mask, resolve_element};
use sigiledit_save::SaveMode;

use super::view::AgentView;

/// What `request_save` answers when the user chooses *Deny*.
pub const REJECTED: &str = "rejected by user";

/// What an edit tool answers while an agent's request to save waits for
/// the user: the prompt shows the edits as they were asked for, so none
/// is added under it.
pub const SAVE_WAITING: &str = "An agent's request to save is waiting for the user in SigilEdit. \
                                Try again once they have answered it. Nothing was changed.";

/// What an edit tool answers while the user has the *Save changes* dialog
/// open: its dry run shows what the save writes, so nothing is added under
/// it.
pub const SAVE_DIALOG_OPEN: &str = "The user is saving in SigilEdit's Save changes dialog. Try \
                                    again once it has closed. Nothing was changed.";

/// (0008,103E) Series Description: where a command's place, the series'
/// name, is read from.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;

/// A tool's description, then the untrusted note.
macro_rules! described {
    ($text:literal) => {
        concat!($text, " ", sigiledit_mcp::untrusted_note!())
    };
}

/// An edit an agent asks for, as the tool read its arguments. Paths are
/// written as `get_tags` writes them; the UI thread reads them in the
/// file ([`sigiledit_model::tags::parse_path`]).
#[derive(Clone, Debug, PartialEq)]
pub enum EditOp {
    /// `set_element`: sets the value of the element at `path` to `value`.
    Set {
        /// The open file.
        file: FileId,
        /// The element.
        path: String,
        /// The value, as it would be typed.
        value: String,
    },
    /// `add_element`: adds an element, empty, at the top level or in the
    /// item `into`.
    Add {
        /// The open file.
        file: FileId,
        /// The item, or `None` for the top level.
        into: Option<String>,
        /// What to add.
        element: NewElement,
    },
    /// `delete_element`: deletes the element at `path`.
    Delete {
        /// The open file.
        file: FileId,
        /// The element.
        path: String,
    },
    /// `add_sequence_item`: adds an empty item to the sequence at `path`,
    /// at its end, or after the item `path` names.
    AddItem {
        /// The open file.
        file: FileId,
        /// The sequence, or one of its items.
        path: String,
    },
    /// `remove_sequence_item`: removes the item at `path`.
    RemoveItem {
        /// The open file.
        file: FileId,
        /// The item.
        path: String,
    },
    /// `bulk_edit`: sets the top-level element `tag` to `value` in each of
    /// `files` that has it.
    Bulk {
        /// The files, as a selection in the patient tree.
        files: Vec<FileId>,
        /// The element.
        tag: u32,
        /// The value.
        value: String,
    },
    /// `set_beam_angle`: sets `angle` of beam `beam` (its item, from 0) of
    /// the plan `file` to `value`, as editing it in the plan view does.
    SetAngle {
        /// The open RTPLAN.
        file: FileId,
        /// The beam's item of the Beam Sequence, from 0.
        beam: usize,
        /// Gantry, collimator or couch.
        angle: Angle,
        /// The new angle, in degrees.
        value: f64,
    },
    /// `set_beam_angle` on an arc's gantry: makes `change` by `choice`, as
    /// the arc dialog does.
    EditArc {
        /// The open RTPLAN.
        file: FileId,
        /// The beam's item of the Beam Sequence, from 0.
        beam: usize,
        /// The change, in degrees.
        change: f64,
        /// The whole arc, its start or its stop.
        choice: ArcChoice,
    },
    /// `shift_isocenter`: shifts every beam's isocenter of the plan `file`
    /// by `offset`, (x, y, z) in mm, as the *Shift isocenter* dialog does.
    ShiftIsocenter {
        /// The open RTPLAN.
        file: FileId,
        /// The shift, in mm, in DICOM patient coordinates.
        offset: [f64; 3],
    },
    /// `scale_mu`: scales the MU of Fraction Group `group` (its item, from
    /// 0) of the plan `file` by `mode`, as the *Scale MU* dialog does.
    ScaleMu {
        /// The open RTPLAN.
        file: FileId,
        /// The Fraction Group's item, from 0.
        group: usize,
        /// A factor, or a target total.
        mode: ScaleMode,
    },
    /// `rename_structure`: renames the structure `roi_number` of the
    /// structure set `file` to `name`, as *Rename…* does.
    RenameStructure {
        /// The open RTSTRUCT.
        file: FileId,
        /// The structure's ROI Number.
        roi_number: String,
        /// The new name.
        name: String,
    },
    /// `recolor_structure`: sets the display colour of the structure
    /// `roi_number` of the structure set `file`, as *Change color…* does.
    RecolorStructure {
        /// The open RTSTRUCT.
        file: FileId,
        /// The structure's ROI Number.
        roi_number: String,
        /// Red, green and blue.
        color: [u8; 3],
    },
    /// `regenerate_uids`: regenerates the UIDs of `kinds` of `files`, with
    /// every reference, as the *Regenerate UIDs* dialog does in its
    /// default state: no duplicate reference picked, no shared UID joined.
    RegenerateUids {
        /// The set.
        files: Vec<FileId>,
        /// The kinds of UID ticked.
        kinds: UidKinds,
    },
}

/// The element `add_element` adds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewElement {
    /// A standard element, with `vr`, or the dictionary's one VR.
    Standard {
        /// The tag.
        tag: u32,
        /// The VR; `None` when the dictionary gives one.
        vr: Option<String>,
    },
    /// A private element of `creator` in the odd `group`.
    Private {
        /// The group.
        group: u16,
        /// The Private Creator.
        creator: String,
        /// The VR.
        vr: String,
    },
}

/// One changed element of an edit, as the tool returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedLine {
    /// The file.
    pub file: FileId,
    /// The element's tags, outermost first, which decide its masking.
    pub source: Vec<u32>,
    /// The tag.
    pub tag: u32,
    /// The element's name with its item place, as pending changes shows it.
    pub label: String,
    /// The value before, as pending changes shows it.
    pub old: String,
    /// The value after, as pending changes shows it.
    pub new: String,
}

/// What a bulk edit left alone, as its dialog counts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Files without the element.
    pub missing: usize,
    /// Elements that already hold the value.
    pub unchanged: usize,
    /// Elements that cannot be edited in place.
    pub not_editable: usize,
    /// Values that cannot be stored, left unchanged.
    pub blocked: usize,
}

/// What an edit did: its command, and the pending changes after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditOutcome {
    /// The workspace's revision after the edit.
    pub revision: u64,
    /// The command's kind.
    pub kind: CommandKind,
    /// The command's title in pending changes.
    pub title: String,
    /// Where it is: the series' name.
    pub place: String,
    /// The tool named on the command.
    pub tool: Option<String>,
    /// One per changed element.
    pub lines: Vec<ChangedLine>,
    /// How many commands are pending, this one included.
    pub pending: usize,
    /// For a bulk edit, what it left alone.
    pub skipped: Option<Skipped>,
    /// Where the title quotes a value read from a file (an RT command's
    /// title names a beam, plan or structure): that value's tags, so the
    /// title is a field of the envelope, masked as the value is. `None`
    /// for a title of SigilEdit's own words only.
    pub title_source: Option<Vec<u32>>,
    /// What else SigilEdit says of the edit, such as a ROI Observation
    /// Label left as it was.
    pub notes: Vec<Note>,
}

/// A sentence of SigilEdit's about an edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The sentence.
    pub text: String,
    /// Where it quotes a value read from a file, that value's tags: the
    /// sentence is then a field of the envelope, masked as the value is.
    pub source: Option<Vec<u32>>,
}

impl Note {
    /// The note as a result gives it: the sentence, or its field.
    pub fn to_json(&self, envelope: &Envelope) -> Value {
        match &self.source {
            Some(source) => envelope.field(source, &self.text),
            None => self.text.clone().into(),
        }
    }
}

impl EditOutcome {
    /// `command`, just applied to `workspace`.
    pub fn of(workspace: &Workspace, command: &Command) -> Self {
        let lines = command
            .changes
            .iter()
            .zip(&command.description.lines)
            .map(|(change, line)| {
                let path = change.path();
                let source: Vec<u32> = path
                    .steps
                    .iter()
                    .map(|step| step.sequence)
                    .chain(std::iter::once(path.tag))
                    .collect();
                ChangedLine {
                    file: change.file(),
                    source,
                    tag: path.tag,
                    label: line.label.clone(),
                    old: line.old.clone(),
                    new: line.new.clone(),
                }
            })
            .collect();
        EditOutcome {
            revision: workspace.revision(),
            kind: command.kind,
            title: command.description.title.clone(),
            place: command.description.place.clone(),
            tool: command.tool.clone(),
            lines,
            pending: workspace.pending().len(),
            skipped: None,
            title_source: None,
            notes: Vec::new(),
        }
    }

    /// The tool's data: every value read from or written to a file is a
    /// field of `envelope`.
    pub fn to_json(&self, envelope: &Envelope) -> Value {
        let lines: Vec<Value> = self
            .lines
            .iter()
            .map(|line| {
                json!({
                    "file_id": line.file.0,
                    "tag": tag_text(line.tag),
                    "label": line.label,
                    "old": envelope.field(&line.source, &line.old),
                    "new": envelope.field(&line.source, &line.new),
                })
            })
            .collect();
        let mut data = Map::new();
        data.insert("revision".into(), self.revision.into());
        data.insert("kind".into(), format!("{:?}", self.kind).into());
        data.insert(
            "title".into(),
            match &self.title_source {
                Some(source) => envelope.field(source, &self.title),
                None => self.title.clone().into(),
            },
        );
        data.insert(
            "place".into(),
            envelope.field(&[SERIES_DESCRIPTION], &self.place),
        );
        data.insert("source".into(), "Agent".into());
        data.insert(
            "tool".into(),
            self.tool.clone().map_or(Value::Null, Value::from),
        );
        data.insert("changes".into(), lines.into());
        data.insert("pending_commands".into(), self.pending.into());
        data.insert("written_to_disk".into(), false.into());
        if let Some(skipped) = &self.skipped {
            data.insert(
                "skipped".into(),
                json!({
                    "files_without_the_element": skipped.missing,
                    "unchanged": skipped.unchanged,
                    "not_editable": skipped.not_editable,
                    "blocked": skipped.blocked,
                }),
            );
        }
        if !self.notes.is_empty() {
            let notes: Vec<Value> = self
                .notes
                .iter()
                .map(|note| note.to_json(envelope))
                .collect();
            data.insert("notes".into(), notes.into());
        }
        Value::Object(data)
    }
}

/// What an approved save wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveOutcome {
    /// In place, or copies.
    pub mode: SaveMode,
    /// How many files were written.
    pub files_written: usize,
    /// Whether the change log was written.
    pub change_log_written: bool,
}

impl SaveOutcome {
    /// The tool's data.
    pub fn to_json(&self) -> Value {
        json!({
            "approved": true,
            "mode": mode_name(self.mode),
            "files_written": self.files_written,
            "change_log_written": self.change_log_written,
        })
    }
}

/// `mode` as `request_save` names it.
pub fn mode_name(mode: SaveMode) -> &'static str {
    match mode {
        SaveMode::InPlace => "in_place",
        SaveMode::Copies => "copies",
    }
}

/// Adds the edit tools and `request_save` to `registry`, handing their
/// requests to the UI thread through `view`.
pub fn register(registry: &mut ToolRegistry, view: Arc<AgentView>) {
    for tool in tools(view) {
        registry.add(tool);
    }
}

/// The schema of a file_id argument.
pub(crate) fn file_id_schema() -> Value {
    json!({ "type": "integer", "minimum": 0, "description": "An instance's file_id, from list_series." })
}

/// The schema of a path argument.
fn path_schema(what: &str) -> Value {
    json!({
        "type": "string",
        "description": format!(
            "{what}, as get_tags writes paths: each tag, each item numbered from 1, such as \
             (300A,00B0)[1]/(300A,0111)[1]/(300A,011E)."
        ),
    })
}

/// The tools: see the module documentation.
fn tools(view: Arc<AgentView>) -> Vec<Tool> {
    vec![
        edit_tool(
            "set_element",
            described!(
                "Sets the value of one element of an open file, as editing its value in place in \
                 SigilEdit's tag table does, with the same checks. The edit is added to SigilEdit's \
                 pending changes, labelled as from the agent and this tool; nothing is written to \
                 disk until the user saves. A value SigilEdit would block (wrong VR, VM or \
                 character set) is refused with the reason. A UID is set alone: no reference to it \
                 is changed."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_id": file_id_schema(),
                    "path": path_schema("The element"),
                    "value": { "type": "string", "description": "The new value, as it would be typed; multiple values separated by \\." },
                },
                "required": ["file_id", "path", "value"],
                "additionalProperties": false,
            }),
            view.clone(),
            |arguments| {
                Ok(EditOp::Set {
                    file: file_id(arguments, "file_id")?,
                    path: text(arguments, "path")?,
                    value: text(arguments, "value")?,
                })
            },
        ),
        edit_tool(
            "add_element",
            described!(
                "Adds one empty element to an open file, in tag order, at the top level or in the \
                 item into names, as Edit › Add Element… does. Give tag (a tag or keyword) for a \
                 standard element, with vr when the dictionary gives it several; or private_group \
                 and private_creator, with vr, for a private element, whose creator's block is \
                 reserved first when it has none there. The edit is added to SigilEdit's pending \
                 changes; nothing is written to disk until the user saves."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_id": file_id_schema(),
                    "into": path_schema("The item to add into; the top level when absent"),
                    "tag": { "type": "string", "description": "A standard element's tag, such as (0008,0080), or its keyword." },
                    "vr": { "type": "string", "description": "The VR, such as LO." },
                    "private_group": { "type": "string", "description": "A private element's odd group, in hex, such as 0009." },
                    "private_creator": { "type": "string", "description": "A private element's Private Creator." },
                },
                "required": ["file_id"],
                "additionalProperties": false,
            }),
            view.clone(),
            add_op,
        ),
        edit_tool(
            "delete_element",
            described!(
                "Deletes one element of an open file, a sequence with its items included, as Edit \
                 › Delete Element does, with the same checks. The edit is added to SigilEdit's \
                 pending changes; nothing is written to disk until the user saves."
            ),
            json!({
                "type": "object",
                "properties": { "file_id": file_id_schema(), "path": path_schema("The element") },
                "required": ["file_id", "path"],
                "additionalProperties": false,
            }),
            view.clone(),
            |arguments| {
                Ok(EditOp::Delete {
                    file: file_id(arguments, "file_id")?,
                    path: text(arguments, "path")?,
                })
            },
        ),
        edit_tool(
            "add_sequence_item",
            described!(
                "Adds one empty item to a sequence of an open file: at its end when path names the \
                 sequence, or after the item path names, as SigilEdit's Add item does. The edit is \
                 added to SigilEdit's pending changes; nothing is written to disk until the user \
                 saves."
            ),
            json!({
                "type": "object",
                "properties": { "file_id": file_id_schema(), "path": path_schema("The sequence, or one of its items") },
                "required": ["file_id", "path"],
                "additionalProperties": false,
            }),
            view.clone(),
            |arguments| {
                Ok(EditOp::AddItem {
                    file: file_id(arguments, "file_id")?,
                    path: text(arguments, "path")?,
                })
            },
        ),
        edit_tool(
            "remove_sequence_item",
            described!(
                "Removes one item of a sequence of an open file, as SigilEdit's Remove item does; \
                 the items after it keep their order. The edit is added to SigilEdit's pending \
                 changes; nothing is written to disk until the user saves."
            ),
            json!({
                "type": "object",
                "properties": { "file_id": file_id_schema(), "path": path_schema("The item, such as (300A,00B0)[2]") },
                "required": ["file_id", "path"],
                "additionalProperties": false,
            }),
            view.clone(),
            |arguments| {
                Ok(EditOp::RemoveItem {
                    file: file_id(arguments, "file_id")?,
                    path: text(arguments, "path")?,
                })
            },
        ),
        edit_tool(
            "bulk_edit",
            described!(
                "Sets one top-level element to one value in every open file given, as one command, \
                 as Edit › Bulk Edit Selection… does. Files without the element are skipped, values \
                 SigilEdit would block are left unchanged, and the counts are returned. The edit is \
                 added to SigilEdit's pending changes; nothing is written to disk until the user \
                 saves."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_ids": { "type": "array", "items": file_id_schema(), "minItems": 1 },
                    "tag": { "type": "string", "description": "The element's tag, such as (0008,0080), or its keyword." },
                    "value": { "type": "string" },
                },
                "required": ["file_ids", "tag", "value"],
                "additionalProperties": false,
            }),
            view.clone(),
            |arguments| {
                let files = match arguments.get("file_ids") {
                    Some(Value::Array(ids)) if !ids.is_empty() => ids
                        .iter()
                        .map(|id| id.as_u64().map(FileId))
                        .collect::<Option<Vec<_>>>()
                        .ok_or("file_ids must be a list of file_ids.")?,
                    _ => return Err("file_ids must list at least one file_id.".to_owned()),
                };
                Ok(EditOp::Bulk {
                    files,
                    tag: element_tag(&text(arguments, "tag")?)?,
                    value: text(arguments, "value")?,
                })
            },
        ),
        request_save_tool(view),
    ]
}

/// Reads an edit tool's arguments into its [`EditOp`].
pub(crate) type ReadOp = fn(&Value) -> Result<EditOp, String>;

/// An edit tool: reads its arguments, hands the edit to the UI thread, and
/// returns what it did in an envelope that masks unless the user unmasked.
pub(crate) fn edit_tool(
    name: &'static str,
    description: &'static str,
    input_schema: Value,
    view: Arc<AgentView>,
    read: ReadOp,
) -> Tool {
    Tool {
        name,
        description,
        input_schema,
        path_arguments: &[],
        run: Arc::new(move |arguments: &Value, _: &dyn SessionContext| {
            let op = read(arguments)?;
            let outcome = view.submit_edit(name, op)?;
            let rule = |path: &[u32]| mask::is_masked(path);
            let envelope = Envelope::new(!view.unmasked(), &rule);
            Ok(envelope.result(outcome.to_json(&envelope)))
        }),
    }
}

/// `request_save`.
fn request_save_tool(view: Arc<AgentView>) -> Tool {
    Tool {
        name: "request_save",
        description: described!(
            "Asks the user to save SigilEdit's pending changes, the user's own edits included. \
             SigilEdit shows the user the Agent asks to save prompt and this call waits, with no \
             timeout, for the answer: Approve save writes the files, Deny answers \"rejected by \
             user\" and the edits stay pending. mode is in_place (the default), which saves the \
             files where they were opened, or copies, which writes copies to the output folder set \
             in Tools › Agent Access (MCP). A save in place is refused, and nothing written, \
             while any file it would write lies outside the agent folders; ask for copies \
             then."
        ),
        input_schema: json!({
            "type": "object",
            "properties": { "mode": { "type": "string", "enum": ["in_place", "copies"] } },
            "additionalProperties": false,
        }),
        path_arguments: &[],
        run: Arc::new(move |arguments: &Value, context: &dyn SessionContext| {
            let mode = match arguments.get("mode") {
                None | Some(Value::Null) => SaveMode::InPlace,
                Some(Value::String(mode)) if mode == "in_place" => SaveMode::InPlace,
                Some(Value::String(mode)) if mode == "copies" => SaveMode::Copies,
                Some(_) => return Err("mode must be in_place or copies.".to_owned()),
            };
            let client = context
                .client()
                .unwrap_or(sigiledit_mcp::handler::UNNAMED_CLIENT);
            let outcome = view.submit_save(context.connection(), client, mode)?;
            let rule = |path: &[u32]| mask::is_masked(path);
            let envelope = Envelope::new(!view.unmasked(), &rule);
            Ok(envelope.result(outcome.to_json()))
        }),
    }
}

/// The file `name` of `arguments`.
pub(crate) fn file_id(arguments: &Value, name: &str) -> Result<FileId, String> {
    arguments
        .get(name)
        .and_then(Value::as_u64)
        .map(FileId)
        .ok_or_else(|| format!("{name} must be a file_id, from list_series."))
}

/// The text `name` of `arguments`, which must be given.
pub(crate) fn text(arguments: &Value, name: &str) -> Result<String, String> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{name} must be text."))
}

/// The text `name` of `arguments`; `None` when not given.
pub(crate) fn optional_text(arguments: &Value, name: &str) -> Result<Option<String>, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{name} must be text.")),
    }
}

/// The tag `query` names: a tag, or a keyword or name, as the bulk edit
/// dialog reads it.
pub(crate) fn element_tag(query: &str) -> Result<u32, String> {
    resolve_element(query)
        .map(|choice| choice.tag)
        .ok_or_else(|| format!("{query:?} is not a tag such as (0008,0080), nor a keyword."))
}

/// `add_element`'s arguments.
fn add_op(arguments: &Value) -> Result<EditOp, String> {
    let file = file_id(arguments, "file_id")?;
    let into = optional_text(arguments, "into")?.filter(|into| !into.trim().is_empty());
    let vr = optional_text(arguments, "vr")?;
    let tag = optional_text(arguments, "tag")?;
    let group = optional_text(arguments, "private_group")?;
    let creator = optional_text(arguments, "private_creator")?;
    let element = match (tag, group, creator) {
        (Some(tag), None, None) => NewElement::Standard {
            tag: element_tag(&tag)?,
            vr,
        },
        (None, Some(group), Some(creator)) => {
            let group = u16::from_str_radix(group.trim(), 16)
                .ok()
                .filter(|_| group.trim().len() == 4)
                .ok_or("private_group must be four hex digits, such as 0009.")?;
            NewElement::Private {
                group,
                creator,
                vr: vr.ok_or("A private element needs its vr.")?,
            }
        }
        _ => {
            return Err(
                "Give tag for a standard element, or private_group and private_creator for a \
                 private one."
                    .to_owned(),
            );
        }
    };
    Ok(EditOp::Add {
        file,
        into,
        element,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sigiledit_mcp::UNTRUSTED_NOTE;

    // @req-12.4 @unit: each edit tool reads its arguments into the edit
    // it hands the UI thread, and refuses arguments it cannot read.
    #[test]
    fn arguments_are_read_into_edits() {
        assert_eq!(
            add_op(&json!({ "file_id": 3, "tag": "InstitutionName" })),
            Ok(EditOp::Add {
                file: FileId(3),
                into: None,
                element: NewElement::Standard {
                    tag: 0x0008_0080,
                    vr: None
                },
            })
        );
        assert_eq!(
            add_op(&json!({
                "file_id": 3, "into": "(300A,00B0)[1]", "private_group": "0009",
                "private_creator": "ACME", "vr": "LO",
            })),
            Ok(EditOp::Add {
                file: FileId(3),
                into: Some("(300A,00B0)[1]".to_owned()),
                element: NewElement::Private {
                    group: 0x0009,
                    creator: "ACME".to_owned(),
                    vr: "LO".to_owned()
                },
            })
        );
        for bad in [
            json!({ "file_id": 3 }),
            json!({ "file_id": 3, "tag": "(0008,0080)", "private_group": "0009" }),
            json!({ "file_id": 3, "private_group": "9", "private_creator": "A", "vr": "LO" }),
            json!({ "file_id": 3, "private_group": "0009", "private_creator": "A" }),
            json!({ "file_id": "x", "tag": "(0008,0080)" }),
            json!({ "file_id": 3, "tag": "Not A Keyword" }),
        ] {
            assert!(add_op(&bad).is_err(), "{bad}");
        }
        assert_eq!(element_tag("00080080"), Ok(0x0008_0080));
        assert_eq!(element_tag("(0009,1001)"), Ok(0x0009_1001));
    }

    // @req-12.11 @unit: an edit's old and new values are envelope fields,
    // masked for an identifying element and in full for an RT one; the
    // place, the series' name, is masked too.
    #[test]
    fn an_edits_values_are_masked_fields() {
        let outcome = EditOutcome {
            revision: 7,
            kind: CommandKind::SetValue,
            title: "Set 2 values".to_owned(),
            place: "CT-Sim".to_owned(),
            tool: Some("set_element".to_owned()),
            lines: vec![
                ChangedLine {
                    file: FileId(1),
                    source: vec![0x0010_0010],
                    tag: 0x0010_0010,
                    label: "Patient's Name".to_owned(),
                    old: "DOE^JANE".to_owned(),
                    new: "ROE^RICHARD".to_owned(),
                },
                ChangedLine {
                    file: FileId(2),
                    source: vec![0x300A_00B0, 0x300A_0111, 0x300A_011E],
                    tag: 0x300A_011E,
                    label: "Gantry Angle [beam 1, cp 1]".to_owned(),
                    old: "180".to_owned(),
                    new: "181".to_owned(),
                },
            ],
            pending: 2,
            skipped: None,
            title_source: None,
            notes: Vec::new(),
        };
        let rule = |path: &[u32]| mask::is_masked(path);
        let envelope = Envelope::new(true, &rule);
        let data = outcome.to_json(&envelope);
        let text = data.to_string();
        assert!(!text.contains("DOE^JANE") && !text.contains("ROE^RICHARD"));
        assert!(!text.contains("CT-Sim"), "{text}");
        assert_eq!(data["changes"][0]["old"]["masked"], true);
        assert_eq!(data["changes"][0]["new"]["source"], "file_content");
        assert_eq!(data["changes"][1]["new"]["value"], "181");
        assert_eq!(data["changes"][1]["tag"], "(300A,011E)");
        assert_eq!(data["tool"], "set_element");
        assert_eq!(data["source"], "Agent");
        assert_eq!(data["written_to_disk"], false);
        assert_eq!(data["pending_commands"], 2);
        let unmasked = Envelope::new(false, &rule);
        assert_eq!(
            outcome.to_json(&unmasked)["changes"][0]["new"]["value"],
            "ROE^RICHARD"
        );
    }

    // @req-12.11 @req-12.4 @unit: every new tool says tag values are
    // untrusted data, and takes no path argument the handler would check
    // against the agent folders: they name elements, not files.
    #[test]
    fn every_edit_tool_says_tag_values_are_untrusted() {
        let mut registry = ToolRegistry::empty();
        register(&mut registry, Arc::new(AgentView::new()));
        assert_eq!(
            registry.names(),
            [
                "add_element",
                "add_sequence_item",
                "bulk_edit",
                "delete_element",
                "remove_sequence_item",
                "request_save",
                "set_element",
            ]
        );
        for name in registry.names() {
            let tool = registry.get(name).unwrap();
            assert!(tool.description.ends_with(UNTRUSTED_NOTE), "{name}");
            assert!(tool.path_arguments.is_empty(), "{name}");
        }
        assert!(
            registry
                .get("set_element")
                .unwrap()
                .description
                .contains("no reference")
        );
    }

    use crate::Session;
    use crate::agent::tools::tests::{call, connected};
    use crate::test_support::SessionDir;
    use sigiledit_model::Source;

    /// Calls the tool `name` on a thread of its own, as a connection
    /// does, while this thread takes its request, as the event loop
    /// would.
    pub(crate) fn run(
        session: &Session,
        tools: &ToolRegistry,
        name: &str,
        arguments: Value,
    ) -> Result<Value, String> {
        let tools = tools.clone();
        let name = name.to_owned();
        let running = std::thread::spawn(move || call(&tools, &name, arguments));
        loop {
            session.agent().take_events();
            if running.is_finished() {
                return running.join().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The data of a successful call.
    pub(crate) fn ran(
        session: &Session,
        tools: &ToolRegistry,
        name: &str,
        arguments: Value,
    ) -> Value {
        run(session, tools, name, arguments).unwrap()["structuredContent"]["data"].clone()
    }

    /// The open file named `name`.
    pub(crate) fn id(session: &Session, name: &str) -> u64 {
        session
            .workspace()
            .files()
            .iter()
            .find(|open| open.location.file_name() == name)
            .unwrap_or_else(|| panic!("{name} is open"))
            .id
            .0
    }

    /// The latest pending command's kind, source and tool.
    pub(crate) fn last(session: &Session) -> (CommandKind, Source, Option<String>) {
        let workspace = session.workspace();
        let command = workspace.pending().last().expect("a pending command");
        (command.kind, command.source, command.tool.clone())
    }

    // @req-12.4 @req-12.7 @req-12.8 @req-12.11 @unit: set_element sets one
    // value as an agent's command named with the tool, in pending changes
    // only: the file on disk is unchanged. An identifying value comes back
    // masked, an RT one in full. A value the UI blocks is refused with its
    // reason, and so are a path and a file that are not there; nothing
    // changes then.
    #[test]
    fn set_element_stages_a_masked_agent_edit() {
        let dir = SessionDir::new("agent-set-element");
        let (session, tools) = connected(&dir);
        let ct = id(&session, "ct-001.dcm");
        let on_disk = std::fs::read(dir.path("patient/ct/ct-001.dcm")).unwrap();
        let data = ran(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": ct, "path": "(0008,0080)", "value": "AGENT HOSPITAL" }),
        );
        assert_eq!(
            last(&session),
            (
                CommandKind::SetValue,
                Source::Agent,
                Some("set_element".to_owned())
            )
        );
        assert_eq!(data["tool"], "set_element");
        assert_eq!(data["changes"][0]["new"]["masked"], true);
        assert_eq!(data["changes"][0]["new"]["source"], "file_content");
        assert!(!data.to_string().contains("AGENT HOSPITAL"));
        assert_eq!(data["pending_commands"], 1);
        assert_eq!(data["revision"], session.workspace().revision());
        assert_eq!(
            std::fs::read(dir.path("patient/ct/ct-001.dcm")).unwrap(),
            on_disk
        );
        let card = session.window().get_pending_cards();
        let card = slint::Model::row_data(&card, 0).unwrap();
        assert_eq!(
            (card.badge.as_str(), card.tool.as_str()),
            ("AGENT", "set_element")
        );

        let plan = id(&session, "rtplan-01.dcm");
        let gantry = "(300A,00B0)[1]/(300A,0111)[1]/(300A,011E)";
        let data = ran(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": plan, "path": gantry, "value": "181" }),
        );
        assert_eq!(data["changes"][0]["new"]["masked"], false);
        assert_eq!(data["changes"][0]["new"]["value"], "181");
        assert_eq!(data["changes"][0]["tag"], "(300A,011E)");

        let pending = session.workspace().pending().len();
        let blocked = run(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": plan, "path": gantry, "value": "not an angle" }),
        )
        .unwrap_err();
        assert!(!blocked.is_empty());
        for (file, path) in [
            (plan, "(300A,00B0)[99]/(300A,00C0)"),
            (plan, "(9999,0010)"),
            (9_999, "(0008,0080)"),
        ] {
            let error = run(
                &session,
                &tools,
                "set_element",
                json!({ "file_id": file, "path": path, "value": "1" }),
            )
            .unwrap_err();
            assert!(!error.is_empty(), "{path}");
        }
        assert_eq!(
            session.workspace().pending().len(),
            pending,
            "nothing changed"
        );
    }

    // @req-12.4 @req-12.8 @unit: add_element, delete_element and the item
    // tools each stage one command of the UI action's kind, from the agent,
    // named with the tool; what the UI refuses they refuse; each undoes as
    // one step.
    #[test]
    fn the_tag_tools_stage_the_ui_commands() {
        let dir = SessionDir::new("agent-tag-tools");
        let (session, tools) = connected(&dir);
        let ct = id(&session, "ct-001.dcm");
        let plan = id(&session, "rtplan-01.dcm");
        let steps: [(&str, Value, CommandKind); 5] = [
            (
                "add_element",
                json!({ "file_id": ct, "tag": "OperatorsName" }),
                CommandKind::AddElement,
            ),
            (
                "add_element",
                json!({ "file_id": ct, "private_group": "0009", "private_creator": "AGENT", "vr": "LO" }),
                CommandKind::AddPrivateElement,
            ),
            (
                "delete_element",
                json!({ "file_id": ct, "path": "(0008,0050)" }),
                CommandKind::DeleteElement,
            ),
            (
                "add_sequence_item",
                json!({ "file_id": plan, "path": "(300A,00B0)" }),
                CommandKind::ItemAdd,
            ),
            (
                "remove_sequence_item",
                json!({ "file_id": plan, "path": "(300A,00B0)[1]" }),
                CommandKind::ItemRemove,
            ),
        ];
        for (count, (tool, arguments, kind)) in steps.into_iter().enumerate() {
            let data = ran(&session, &tools, tool, arguments);
            assert_eq!(
                last(&session),
                (kind, Source::Agent, Some(tool.to_owned())),
                "{tool}"
            );
            assert_eq!(data["pending_commands"], count + 1);
        }
        let error = run(
            &session,
            &tools,
            "add_element",
            json!({ "file_id": ct, "tag": "OperatorsName" }),
        )
        .unwrap_err();
        assert!(error.contains("already present"), "{error}");
        let error = run(
            &session,
            &tools,
            "remove_sequence_item",
            json!({ "file_id": plan, "path": "(300A,00B0)" }),
        )
        .unwrap_err();
        assert!(!error.is_empty());
        let error = run(
            &session,
            &tools,
            "add_element",
            json!({ "file_id": ct, "into": "(0008,0080)", "tag": "OperatorsName" }),
        )
        .unwrap_err();
        assert!(error.contains("into must name an item"), "{error}");
        assert_eq!(session.workspace().pending().len(), 5);
        assert!(session.undo());
        assert_eq!(session.workspace().pending().len(), 4);
    }

    // @req-12.4 @req-12.8 @unit: bulk_edit sets one element in every file
    // given, as one bulk edit from the agent, and counts what it left
    // alone; a file that is not open is refused.
    #[test]
    fn bulk_edit_sets_the_files_given() {
        let dir = SessionDir::new("agent-bulk-edit");
        let (session, tools) = connected(&dir);
        let files = [
            id(&session, "ct-001.dcm"),
            id(&session, "ct-002.dcm"),
            id(&session, "rtplan-01.dcm"),
        ];
        let data = ran(
            &session,
            &tools,
            "bulk_edit",
            json!({ "file_ids": files, "tag": "InstitutionName", "value": "AGENT" }),
        );
        assert_eq!(
            last(&session),
            (
                CommandKind::BulkEdit,
                Source::Agent,
                Some("bulk_edit".to_owned())
            )
        );
        let changed = data["changes"].as_array().unwrap().len();
        let skipped = &data["skipped"];
        let left = skipped["files_without_the_element"].as_u64().unwrap()
            + skipped["unchanged"].as_u64().unwrap()
            + skipped["not_editable"].as_u64().unwrap()
            + skipped["blocked"].as_u64().unwrap();
        assert_eq!(changed as u64 + left, 3, "{data}");
        let error = run(
            &session,
            &tools,
            "bulk_edit",
            json!({ "file_ids": [9_999], "tag": "InstitutionName", "value": "AGENT" }),
        )
        .unwrap_err();
        assert!(error.contains("9999"), "{error}");
    }

    // @req-12.7 @req-9.4 @unit: while the user has the Save changes dialog
    // open, an agent's edit is refused and nothing changes, so the save
    // writes only what its dry run listed; once it closes, the edit lands.
    #[test]
    fn edits_wait_while_the_save_dialog_is_open() {
        let dir = SessionDir::new("agent-edit-save-dialog");
        let (session, tools) = connected(&dir);
        let ct = id(&session, "ct-001.dcm");
        let other = id(&session, "ct-002.dcm");
        ran(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": ct, "path": "(0008,0080)", "value": "FIRST" }),
        );
        let window = session.window();
        assert!(session.open_save_dialog());
        let revision = session.workspace().revision();
        let error = run(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": other, "path": "(0008,0080)", "value": "SECOND" }),
        )
        .unwrap_err();
        assert!(error.contains(SAVE_DIALOG_OPEN), "{error}");
        assert_eq!(session.workspace().revision(), revision, "nothing changed");
        assert_eq!(session.workspace().pending().len(), 1);

        window.set_save_open(false);
        ran(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": other, "path": "(0008,0080)", "value": "SECOND" }),
        );
        assert_eq!(session.workspace().pending().len(), 2);
    }

    // @req-12.7 @unit: while an agent's request to save waits, another
    // agent's edit is refused, so the prompt still says what Approve save
    // writes; the approved save writes only the edit the prompt named.
    #[test]
    fn edits_wait_while_a_save_request_waits() {
        let dir = SessionDir::new("agent-edit-save-waits");
        let (session, tools) = connected(&dir);
        let ct = id(&session, "ct-001.dcm");
        let other = id(&session, "ct-002.dcm");
        ran(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": ct, "path": "(0008,0080)", "value": "FIRST HOSPITAL" }),
        );
        let access = session.agent();
        // In place, inside the agent folders (12.10).
        access.add_folder(dir.path("patient"));
        let view = access.view();
        let asking =
            std::thread::spawn(move || view.submit_save(None, "Test Agent", SaveMode::InPlace));
        while access.save_asks() == 0 {
            assert!(!asking.is_finished(), "the request waits");
            access.take_events();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let window = session.window();
        let request = window.get_agent_save_request();
        let error = run(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": other, "path": "(0008,0080)", "value": "SECOND STATION" }),
        )
        .unwrap_err();
        assert!(error.contains(SAVE_WAITING), "{error}");
        assert_eq!(session.workspace().pending().len(), 1, "nothing changed");
        assert_eq!(window.get_agent_save_request(), request);

        window.invoke_agent_save_approve();
        let saved = asking.join().unwrap().expect("the save is written");
        assert_eq!(saved.files_written, 1);
        let written = std::fs::read(dir.path("patient/ct/ct-001.dcm")).unwrap();
        let holds = |text: &[u8]| written.windows(text.len()).any(|w| w == text);
        assert!(holds(b"FIRST HOSPITAL"));
        assert!(!holds(b"SECOND STATION"));

        ran(
            &session,
            &tools,
            "set_element",
            json!({ "file_id": other, "path": "(0008,0080)", "value": "SECOND STATION" }),
        );
        assert_eq!(session.workspace().pending().len(), 1, "edits land again");
    }

    // @req-12.7 @unit: without a session to take it, request_save is
    // refused at once, and a mode it does not know is refused before.
    #[test]
    fn request_save_reads_its_mode() {
        struct Context;
        impl SessionContext for Context {
            fn kind(&self) -> sigiledit_mcp::SessionKind {
                sigiledit_mcp::SessionKind::Windowed
            }
            fn access_on(&self) -> bool {
                true
            }
            fn knows_client(&self, _: &str) -> bool {
                true
            }
            fn folders(&self) -> sigiledit_mcp::AgentFolders {
                sigiledit_mcp::AgentFolders::default()
            }
        }
        let tool = request_save_tool(Arc::new(AgentView::new()));
        let error = (tool.run)(&json!({ "mode": "elsewhere" }), &Context).unwrap_err();
        assert!(error.contains("in_place or copies"));
        assert!((tool.run)(&json!({}), &Context).is_err());
        assert_eq!(mode_name(SaveMode::Copies), "copies");
    }
}
