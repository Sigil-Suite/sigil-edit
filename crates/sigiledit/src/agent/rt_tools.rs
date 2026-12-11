// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The agent's RT semantic tools (12.5) and workflow tools (12.6).
//!
//! | Tool | The UI action it runs |
//! | --- | --- |
//! | `set_beam_angle` | Editing a beam's gantry, collimator or couch angle in the plan view; on an arc's gantry, the arc dialog |
//! | `shift_isocenter` | *Shift isocenter…* in the plan view |
//! | `scale_mu` | *Scale MU…* in the plan view |
//! | `rename_structure` | *Rename…* in the structure set view |
//! | `recolor_structure` | *Change color…* in the structure set view |
//! | `regenerate_uids` | Tools › Regenerate UIDs…, *Add to pending changes*, with no duplicate reference picked and no shared UID given to other files |
//! | `dry_run` | The *Dry run* of a save (9.4), with a regeneration first when asked, as the Regenerate UIDs dialog's *Dry run* |
//! | `deidentify` | Tools › De-identify…, *Write de-identified copies* |
//!
//! The edit tools hand an [`EditOp`] to the UI thread, as the tag tools do
//! ([`super::edit_tools`]): the session runs the same function the dialog
//! runs, with the same checks and refusals, as one command from
//! [`sigiledit_model::Source::Agent`] named with the tool, which lands in
//! pending changes and undoes as one step (12.2, 12.8). Nothing is written
//! to disk.
//!
//! `dry_run` stages nothing and writes nothing: the UI thread works the
//! save out on the workspace as it is, or on a copy with the regeneration
//! asked for.
//!
//! `deidentify` is the one tool that writes. It writes copies only into a
//! new folder inside the output folder set in Tools › Agent Access (MCP),
//! checked by the agent folders' own check (12.10), with the run's change
//! report beside the copies, so inside the output folder too. No saved
//! values are read or written and no copy of the report is kept elsewhere.
//! The run is the *De-identify* dialog's, set up and checked by the
//! dialog's own state on the UI thread; it writes on the tool's thread.
//! Replacement values are never echoed back.
//!
//! Every value a result echoes from a file is an [`Envelope`] field, marked
//! as file content and masked as the read tools mask it (12.11): the old
//! and new values, the title where it quotes a beam, plan or structure, and
//! the sentence a rename says of a ROI Observation Label it left.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Map, Value, json};
use sigiledit_mcp::envelope::Envelope;
use sigiledit_mcp::{SessionContext, Tool, ToolRegistry};
use sigiledit_model::rt::angle::{Angle, ArcChoice};
use sigiledit_model::rt::mu::ScaleMode;
use sigiledit_model::{FileId, UidKinds, check_color, mask};
use sigiledit_standard::DeidOption;

use super::edit_tools::{EditOp, ReadOp, edit_tool, file_id, file_id_schema, text};
use super::view::AgentView;
use crate::deidentify::{DeidentifyState, OFFERED, RowKind};

/// A tool's description, then the untrusted note.
macro_rules! described {
    ($text:literal) => {
        concat!($text, " ", sigiledit_mcp::untrusted_note!())
    };
}

/// What `deidentify` answers when no output folder is set.
pub const NO_OUTPUT_FOLDER: &str = "No output folder is set for agents: the user sets one in \
                                    Tools › Agent Access (MCP). Nothing was written.";

/// The name the folder of an agent's de-identified copies starts with.
pub const DEID_FOLDER: &str = "deidentified";

/// (0008,103E) Series Description: what a stale-dose note quotes.
const SERIES_DESCRIPTION: u32 = 0x0008_103E;

/// What `dry_run` works out, as the tool read its arguments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DryRunSpec {
    /// A regeneration to make first, on a copy: the files and the kinds.
    pub regenerate: Option<(Vec<FileId>, UidKinds)>,
}

/// What `deidentify` is asked to do, as the tool read its arguments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeidSpec {
    /// The patient, by its `list_patients` handle.
    pub patient: Option<usize>,
    /// The files, all of one patient.
    pub files: Option<Vec<FileId>>,
    /// The profile options ticked.
    pub options: Vec<DeidOption>,
    /// *Regenerate UIDs*.
    pub regenerate: bool,
    /// The *Date offset*, as it would be typed.
    pub offset: Option<String>,
    /// The replacement values, by tag, as they would be typed.
    pub values: Vec<(u32, String)>,
}

/// The names `deidentify` takes for the options the dialog offers
/// ([`OFFERED`]).
pub fn option_name(option: DeidOption) -> &'static str {
    match option {
        DeidOption::RetainSafePrivate => "retain_safe_private",
        DeidOption::RetainUids => "retain_uids",
        DeidOption::RetainDeviceIdentity => "retain_device_identity",
        DeidOption::RetainInstitutionIdentity => "retain_institution_identity",
        DeidOption::RetainPatientCharacteristics => "retain_patient_characteristics",
        DeidOption::RetainLongitudinalFullDates => "retain_longitudinal_full_dates",
        DeidOption::RetainLongitudinalModifiedDates => "retain_longitudinal_modified_dates",
        DeidOption::CleanDescriptors => "clean_descriptors",
        DeidOption::CleanStructuredContent => "clean_structured_content",
        DeidOption::CleanGraphics => "clean_graphics",
    }
}

/// Sets the *De-identify* dialog's `state` as `spec` asks, as the user
/// would: each option ticked, *Regenerate UIDs*, the date offset typed and
/// each value typed in its row, a row added first with *+ Add attribute…*
/// where the attribute has none. Refused, naming why, where the dialog
/// would not let it be set. Values are never named back.
pub fn configure_deid(state: &mut DeidentifyState, spec: &DeidSpec) -> Result<(), String> {
    for option in &spec.options {
        let index = OFFERED
            .iter()
            .position(|offered| offered == option)
            .ok_or_else(|| format!("The option {} is not offered.", option_name(*option)))?;
        state.set_option(index, true);
    }
    if spec.regenerate {
        state.set_regenerate(true);
        if !state.regenerate() {
            return Err(
                "Retain UIDs and Regenerate UIDs cannot both be chosen. Nothing was written."
                    .to_owned(),
            );
        }
    }
    let row_of =
        |state: &DeidentifyState, kind: RowKind| state.rows().iter().position(|row| *row == kind);
    if let Some(offset) = &spec.offset
        && let Some(index) = row_of(state, RowKind::Offset)
    {
        state.set_value(index, offset);
    }
    for (tag, value) in &spec.values {
        let index = match row_of(state, RowKind::Tag(*tag)) {
            Some(index) => index,
            None => {
                state.start_adding();
                state.set_add_query(&sigiledit_model::tags::rows::tag_text(*tag));
                let Some(at) = state.add_matches().iter().position(|t| t == tag) else {
                    state.cancel_adding();
                    return Err(format!(
                        "{} is not an attribute the profile replaces with these options, so no \
                         value can be given for it. Nothing was written.",
                        sigiledit_model::tags::rows::tag_text(*tag)
                    ));
                };
                state.add_match(at);
                row_of(state, RowKind::Tag(*tag)).ok_or("The row was not added.")?
            }
        };
        state.set_value(index, value);
    }
    let bad: Vec<String> = state
        .rows()
        .into_iter()
        .filter(|&row| state.problem(row).is_some())
        .map(|row| match row {
            RowKind::Tag(tag) => sigiledit_model::tags::rows::tag_text(tag),
            RowKind::Offset => "date_offset".to_owned(),
        })
        .collect();
    if !bad.is_empty() {
        return Err(format!(
            "Not a valid value for {}, as the De-identify dialog checks it. Nothing was \
             written.",
            bad.join(", ")
        ));
    }
    Ok(())
}

/// Adds the RT and workflow tools to `registry`, handing their requests to
/// the UI thread through `view`.
pub fn register(registry: &mut ToolRegistry, view: Arc<AgentView>) {
    for tool in tools(view) {
        registry.add(tool);
    }
}

/// The tools: see the module documentation.
fn tools(view: Arc<AgentView>) -> Vec<Tool> {
    let roi_number = json!({
        "type": ["string", "integer"],
        "description": "The structure's ROI Number (3006,0022), from summarize_rt.",
    });
    let file_ids = json!({ "type": "array", "items": file_id_schema(), "minItems": 1 });
    let kinds = json!({
        "type": "array",
        "items": { "type": "string", "enum": ["study", "series", "sop", "frame"] },
        "minItems": 1,
        "description": "The UIDs to regenerate: study (Study Instance UID), series (Series \
                        Instance UIDs), sop (SOP Instance UIDs), frame (Frame of Reference UID).",
    });
    let rt_tool = |name, description, schema, read: ReadOp| {
        edit_tool(name, description, schema, view.clone(), read)
    };
    vec![
        rt_tool(
            "set_beam_angle",
            described!(
                "Sets one beam's gantry, collimator or couch angle in an open photon or electron \
                 RTPLAN, as editing it in SigilEdit's plan view does, with the same checks: every \
                 control point of the beam that holds its own value for the angle changes, as \
                 one command, and the value wraps into 0 to 360. For the gantry angle of an arc \
                 beam, give change (degrees, signed) and arc (whole_arc, the default, start or \
                 stop) instead of value, as SigilEdit's arc dialog asks; the rotation direction \
                 is kept. Ion and brachytherapy plans are refused. The edit is added to \
                 SigilEdit's pending changes, labelled as from the agent and this tool; nothing \
                 is written to disk until the user saves, and an RTDOSE of the plan is flagged \
                 as no longer matching it."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_id": file_id_schema(),
                    "beam": { "type": "integer", "minimum": 1, "description": "The beam's item of the Beam Sequence, from 1, as summarize_rt lists the beams." },
                    "angle": { "type": "string", "enum": ["gantry", "collimator", "couch"] },
                    "value": { "type": "number", "description": "The new angle, in degrees." },
                    "change": { "type": "number", "description": "For an arc's gantry: the change, in degrees, signed." },
                    "arc": { "type": "string", "enum": ["whole_arc", "start", "stop"] },
                },
                "required": ["file_id", "beam", "angle"],
                "additionalProperties": false,
            }),
            angle_op,
        ),
        rt_tool(
            "shift_isocenter",
            described!(
                "Shifts the isocenter of every beam of an open photon or electron RTPLAN by x, y \
                 and z, in mm, in the DICOM patient coordinate system (+x Left, +y Posterior, +z \
                 Superior), as SigilEdit's Shift isocenter dialog does, with the same checks: \
                 every Isocenter Position (300A,012C) the plan holds changes, as one command. The \
                 edit is added to SigilEdit's pending changes, labelled as from the agent and \
                 this tool; nothing is written to disk until the user saves, and an RTDOSE of \
                 the plan is flagged as no longer matching it."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_id": file_id_schema(),
                    "x": { "type": "number", "description": "mm, + Left." },
                    "y": { "type": "number", "description": "mm, + Posterior." },
                    "z": { "type": "number", "description": "mm, + Superior." },
                },
                "required": ["file_id", "x", "y", "z"],
                "additionalProperties": false,
            }),
            shift_op,
        ),
        rt_tool(
            "scale_mu",
            described!(
                "Scales the MU of one fraction group of an open photon or electron RTPLAN, by \
                 factor or to a target total, as SigilEdit's Scale MU dialog does, with the same \
                 checks: each Beam Meterset of the group changes, as one command. group is the \
                 fraction group's item, from 1 (default 1). The edit is added to SigilEdit's \
                 pending changes, labelled as from the agent and this tool; nothing is written \
                 to disk until the user saves, and an RTDOSE of the plan is flagged as no longer \
                 matching it."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_id": file_id_schema(),
                    "factor": { "type": "number", "exclusiveMinimum": 0 },
                    "target": { "type": "number", "exclusiveMinimum": 0, "description": "The group's total MU after scaling." },
                    "group": { "type": "integer", "minimum": 1 },
                },
                "required": ["file_id"],
                "additionalProperties": false,
            }),
            scale_op,
        ),
        rt_tool(
            "rename_structure",
            described!(
                "Renames one structure of an open RTSTRUCT, as SigilEdit's Rename dialog does, \
                 with the same checks: its ROI Name (3006,0026) and, where its ROI Observation \
                 Label (3006,0085) is the old name and the new name fits in 16 characters, that \
                 label, as one command. A label left as it was is said so in notes. The edit is \
                 added to SigilEdit's pending changes, labelled as from the agent and this tool; \
                 nothing is written to disk until the user saves."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_id": file_id_schema(),
                    "roi_number": roi_number.clone(),
                    "name": { "type": "string" },
                },
                "required": ["file_id", "roi_number", "name"],
                "additionalProperties": false,
            }),
            rename_op,
        ),
        rt_tool(
            "recolor_structure",
            described!(
                "Sets one structure's display colour in an open RTSTRUCT, as SigilEdit's Change \
                 color dialog does, with the same checks: the ROI Display Color (3006,002A) of \
                 its ROI Contour item, added there when the item has none, as one command. color \
                 is [red, green, blue], each a whole number from 0 to 255. The edit is added to \
                 SigilEdit's pending changes, labelled as from the agent and this tool; nothing \
                 is written to disk until the user saves."
            ),
            json!({
                "type": "object",
                "properties": {
                    "file_id": file_id_schema(),
                    "roi_number": roi_number,
                    "color": { "type": "array", "items": { "type": "integer" }, "minItems": 3, "maxItems": 3 },
                },
                "required": ["file_id", "roi_number", "color"],
                "additionalProperties": false,
            }),
            recolor_op,
        ),
        rt_tool(
            "regenerate_uids",
            described!(
                "Gives the open files given new UIDs of the kinds chosen, and points every \
                 reference to an old UID in the open files at the new one, as SigilEdit's \
                 Regenerate UIDs dialog does, as one command. SOP Class UIDs never change; a \
                 file's Media Storage SOP Instance UID follows its new SOP Instance UID. As the \
                 dialog does by default, a reference to a SOP Instance UID that several open \
                 files share is left unchanged, and open files outside the set keep a Study, \
                 Series or Frame of Reference UID they share with it. Files not open are not \
                 updated. The edit is added to SigilEdit's pending changes, labelled as from the \
                 agent and this tool; nothing is written to disk until the user saves."
            ),
            json!({
                "type": "object",
                "properties": { "file_ids": file_ids.clone(), "kinds": kinds.clone() },
                "required": ["file_ids", "kinds"],
                "additionalProperties": false,
            }),
            regenerate_op,
        ),
        dry_run_tool(view.clone(), file_ids.clone(), kinds),
        deidentify_tool(view, file_ids),
    ]
}

/// The whole number `name` of `arguments`, from 1, as an index from 0;
/// `None` when not given.
fn item(arguments: &Value, name: &str) -> Result<Option<usize>, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .filter(|n| *n >= 1)
            .and_then(|n| usize::try_from(n - 1).ok())
            .map(Some)
            .ok_or_else(|| format!("{name} must be a whole number, from 1.")),
    }
}

/// The number `name` of `arguments`; `None` when not given.
fn number(arguments: &Value, name: &str) -> Result<Option<f64>, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| format!("{name} must be a number.")),
    }
}

/// The file_ids `name` of `arguments`: at least one.
fn file_ids(arguments: &Value, name: &str) -> Result<Vec<FileId>, String> {
    match arguments.get(name) {
        Some(Value::Array(ids)) if !ids.is_empty() => ids
            .iter()
            .map(|id| id.as_u64().map(FileId))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("{name} must be a list of file_ids.")),
        _ => Err(format!("{name} must list at least one file_id.")),
    }
}

/// The UID kinds `name` of `arguments`: at least one, as the dialog needs
/// a box ticked.
fn uid_kinds(arguments: &Value, name: &str) -> Result<UidKinds, String> {
    let wrong = || format!("{name} must list one or more of study, series, sop and frame.");
    let Some(Value::Array(names)) = arguments.get(name) else {
        return Err(wrong());
    };
    let mut kinds = UidKinds::default();
    for kind in names {
        match kind.as_str() {
            Some("study") => kinds.study = true,
            Some("series") => kinds.series = true,
            Some("sop") => kinds.sop = true,
            Some("frame") => kinds.frame = true,
            _ => return Err(wrong()),
        }
    }
    if !kinds.any() {
        return Err(wrong());
    }
    Ok(kinds)
}

/// `set_beam_angle`'s arguments.
fn angle_op(arguments: &Value) -> Result<EditOp, String> {
    let file = file_id(arguments, "file_id")?;
    let beam = item(arguments, "beam")?.ok_or("beam is required.")?;
    let angle = match text(arguments, "angle")?.as_str() {
        "gantry" => Angle::Gantry,
        "collimator" => Angle::Collimator,
        "couch" => Angle::Couch,
        _ => return Err("angle must be gantry, collimator or couch.".to_owned()),
    };
    let value = number(arguments, "value")?;
    let change = number(arguments, "change")?;
    let arc = match arguments.get("arc") {
        None | Some(Value::Null) => None,
        Some(Value::String(arc)) if arc == "whole_arc" => Some(ArcChoice::WholeArc),
        Some(Value::String(arc)) if arc == "start" => Some(ArcChoice::Start),
        Some(Value::String(arc)) if arc == "stop" => Some(ArcChoice::Stop),
        Some(_) => return Err("arc must be whole_arc, start or stop.".to_owned()),
    };
    match (value, change) {
        (Some(value), None) if arc.is_none() => Ok(EditOp::SetAngle {
            file,
            beam,
            angle,
            value,
        }),
        (None, Some(change)) if angle == Angle::Gantry => Ok(EditOp::EditArc {
            file,
            beam,
            change,
            choice: arc.unwrap_or_default(),
        }),
        (None, Some(_)) => {
            Err("change and arc are for the gantry angle of an arc beam only.".to_owned())
        }
        _ => Err(
            "Give value for a new angle, or change (and arc) for an arc's gantry angle.".to_owned(),
        ),
    }
}

/// `shift_isocenter`'s arguments.
fn shift_op(arguments: &Value) -> Result<EditOp, String> {
    let mut offset = [0.0; 3];
    for (at, name) in ["x", "y", "z"].into_iter().enumerate() {
        offset[at] = number(arguments, name)?.ok_or_else(|| format!("{name} is required."))?;
    }
    Ok(EditOp::ShiftIsocenter {
        file: file_id(arguments, "file_id")?,
        offset,
    })
}

/// `scale_mu`'s arguments.
fn scale_op(arguments: &Value) -> Result<EditOp, String> {
    let mode = match (number(arguments, "factor")?, number(arguments, "target")?) {
        (Some(factor), None) => ScaleMode::Factor(factor),
        (None, Some(target)) => ScaleMode::Total(target),
        _ => return Err("Give factor or target, not both.".to_owned()),
    };
    Ok(EditOp::ScaleMu {
        file: file_id(arguments, "file_id")?,
        group: item(arguments, "group")?.unwrap_or(0),
        mode,
    })
}

/// The ROI Number of `arguments`, given as text or a whole number.
fn roi_number(arguments: &Value) -> Result<String, String> {
    match arguments.get("roi_number") {
        Some(Value::String(number)) => Ok(number.clone()),
        Some(Value::Number(number)) if number.is_u64() || number.is_i64() => Ok(number.to_string()),
        _ => Err("roi_number must be a structure's ROI Number, from summarize_rt.".to_owned()),
    }
}

/// `rename_structure`'s arguments.
fn rename_op(arguments: &Value) -> Result<EditOp, String> {
    Ok(EditOp::RenameStructure {
        file: file_id(arguments, "file_id")?,
        roi_number: roi_number(arguments)?,
        name: text(arguments, "name")?,
    })
}

/// `recolor_structure`'s arguments: each channel checked as the dialog
/// checks its field ([`check_color`]), with its message.
fn recolor_op(arguments: &Value) -> Result<EditOp, String> {
    let Some(Value::Array(channels)) = arguments.get("color") else {
        return Err("color must be [red, green, blue].".to_owned());
    };
    let [r, g, b] = channels.as_slice() else {
        return Err("color must be [red, green, blue].".to_owned());
    };
    let entry = |value: &Value| match value {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        _ => String::new(),
    };
    let color =
        check_color([&entry(r), &entry(g), &entry(b)]).map_err(|error| error.to_string())?;
    Ok(EditOp::RecolorStructure {
        file: file_id(arguments, "file_id")?,
        roi_number: roi_number(arguments)?,
        color,
    })
}

/// `regenerate_uids`' arguments.
fn regenerate_op(arguments: &Value) -> Result<EditOp, String> {
    Ok(EditOp::RegenerateUids {
        files: file_ids(arguments, "file_ids")?,
        kinds: uid_kinds(arguments, "kinds")?,
    })
}

/// An envelope that masks unless the user unmasked, for `view`.
fn with_envelope<T>(view: &AgentView, make: impl FnOnce(&Envelope) -> T) -> T {
    let rule = |path: &[u32]| mask::is_masked(path);
    let envelope = Envelope::new(!view.unmasked(), &rule);
    make(&envelope)
}

/// `dry_run`.
fn dry_run_tool(view: Arc<AgentView>, file_ids_schema: Value, kinds: Value) -> Tool {
    Tool {
        name: "dry_run",
        description: described!(
            "Reports what saving SigilEdit's pending changes would do now, as the Save changes \
             dialog's dry run shows it: the files written, the tags changed, the RTDOSE files \
             that would no longer match their plan, a row per file, and the notes. It saves in \
             place where it can, otherwise as copies. With regenerate_uids, it first regenerates \
             those UIDs on a copy, as the Regenerate UIDs dialog's Dry run does. It stages \
             nothing and writes nothing: pending changes and the files on disk are left as they \
             are."
        ),
        input_schema: json!({
            "type": "object",
            "properties": {
                "regenerate_uids": {
                    "type": "object",
                    "properties": { "file_ids": file_ids_schema, "kinds": kinds },
                    "required": ["file_ids", "kinds"],
                    "additionalProperties": false,
                },
            },
            "additionalProperties": false,
        }),
        path_arguments: &[],
        run: Arc::new(move |arguments: &Value, _: &dyn SessionContext| {
            let regenerate = match arguments.get("regenerate_uids") {
                None | Some(Value::Null) => None,
                Some(asked) => Some((file_ids(asked, "file_ids")?, uid_kinds(asked, "kinds")?)),
            };
            let report = view.submit_dry_run(DryRunSpec { regenerate })?;
            // A headless run keeps it for its report (12.9).
            if let Some(journal) = view.journal() {
                journal.update(|run| run.add_dry_run(report.clone()));
            }
            Ok(with_envelope(&view, |envelope| {
                envelope.result(dry_run_json(&report, envelope))
            }))
        }),
    }
}

/// `dry_run`'s data: SigilEdit's counts, and each text that names a file
/// or quotes a value as a field of `envelope`.
pub fn dry_run_json(report: &sigiledit_save::DryRun, envelope: &Envelope) -> Value {
    let rows: Vec<Value> = report
        .rows
        .iter()
        .map(|row| json!({ "file": envelope.field(&[], &row.file), "change": row.change }))
        .collect();
    let mut data = Map::new();
    data.insert("status".into(), report.status.into());
    data.insert("files_written".into(), report.files_written.into());
    data.insert("tags_changed".into(), report.tags_changed.into());
    data.insert("stale_dose".into(), report.stale_dose.into());
    data.insert("rows".into(), rows.into());
    data.insert(
        "stale_notes".into(),
        report
            .stale_notes
            .iter()
            .map(|note| envelope.field(&[SERIES_DESCRIPTION], note))
            .collect::<Vec<_>>()
            .into(),
    );
    data.insert(
        "uid_notes".into(),
        report
            .uid_notes
            .iter()
            .map(|note| envelope.field(&[], note))
            .collect::<Vec<_>>()
            .into(),
    );
    data.insert(
        "agent_note".into(),
        report.agent_note.clone().map_or(Value::Null, Value::from),
    );
    data.insert("staged".into(), false.into());
    data.insert("written_to_disk".into(), false.into());
    Value::Object(data)
}

/// The option `name`, as `deidentify` takes it.
fn deid_option(name: &str) -> Result<DeidOption, String> {
    OFFERED
        .iter()
        .copied()
        .find(|option| option_name(*option) == name)
        .ok_or_else(|| {
            let names: Vec<&str> = OFFERED.iter().map(|o| option_name(*o)).collect();
            format!("options must be among {}.", names.join(", "))
        })
}

/// `deidentify`'s arguments.
fn deid_spec(arguments: &Value) -> Result<DeidSpec, String> {
    let patient = match arguments.get("patient") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("patient must be a handle from list_patients.")?,
        ),
    };
    let files = match arguments.get("file_ids") {
        None | Some(Value::Null) => None,
        Some(_) => Some(file_ids(arguments, "file_ids")?),
    };
    if patient.is_some() == files.is_some() {
        return Err("Give patient or file_ids, not both.".to_owned());
    }
    let options = match arguments.get("options") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| deid_option(name.as_str().unwrap_or_default()))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("options must be a list of option names.".to_owned()),
    };
    let regenerate = match arguments.get("regenerate_uids") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err("regenerate_uids must be true or false.".to_owned()),
    };
    let offset = match arguments.get("date_offset") {
        None | Some(Value::Null) => None,
        Some(Value::Number(days)) => Some(days.to_string()),
        Some(Value::String(days)) => Some(days.clone()),
        Some(_) => return Err("date_offset must be a whole number of days.".to_owned()),
    };
    let values = match arguments.get("values") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(values)) => values
            .iter()
            .map(|(name, value)| {
                let tag = super::edit_tools::element_tag(name)?;
                let value = value
                    .as_str()
                    .ok_or_else(|| format!("The value for {name} must be text."))?;
                Ok((tag, value.to_owned()))
            })
            .collect::<Result<_, String>>()?,
        Some(_) => return Err("values must map tags or keywords to text.".to_owned()),
    };
    Ok(DeidSpec {
        patient,
        files,
        options,
        regenerate,
        offset,
        values,
    })
}

/// The folder an agent's de-identified copies go into: a new folder in
/// the output folder `output`, already resolved, named [`DEID_FOLDER`] and
/// the run's time, not yet taken.
fn deid_folder(output: &Path) -> PathBuf {
    let stamp = crate::change_log::now().1;
    let taken: Vec<String> = std::fs::read_dir(output)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let wanted = format!("{DEID_FOLDER}-{stamp}");
    output.join(sigiledit_save::unique_name(
        taken.iter().map(String::as_str),
        &wanted,
    ))
}

/// `deidentify`.
fn deidentify_tool(view: Arc<AgentView>, file_ids_schema: Value) -> Tool {
    let options: Vec<&str> = OFFERED.iter().map(|o| option_name(*o)).collect();
    Tool {
        name: "deidentify",
        description: described!(
            "De-identifies one patient's open files, as SigilEdit's De-identify dialog does with \
             the Basic Application Confidentiality Profile (PS3.15 Annex E), with the same \
             checks, and writes the de-identified copies into a new folder inside the output \
             folder the user set in Tools › Agent Access (MCP), with the change report beside \
             them. It writes nowhere else, never changes the open files or the originals, and \
             is refused when no output folder is set. Give patient (a handle from \
             list_patients) or file_ids (files of one patient); options, the profile options to \
             apply; regenerate_uids, to give the copies new UIDs with their references \
             updated; date_offset, in whole days; and values, replacement values by tag or \
             keyword, such as {\"PatientID\": \"PT03\"}. Replacement values are never returned. \
             Pixel data is never changed. Returns the number of copies written, the folder, the \
             report and the files not written, with why."
        ),
        input_schema: json!({
            "type": "object",
            "properties": {
                "patient": { "type": "integer", "minimum": 0 },
                "file_ids": file_ids_schema,
                "options": { "type": "array", "items": { "type": "string", "enum": options } },
                "regenerate_uids": { "type": "boolean" },
                "date_offset": { "type": ["integer", "string"] },
                "values": { "type": "object", "additionalProperties": { "type": "string" } },
            },
            "additionalProperties": false,
        }),
        path_arguments: &[],
        run: Arc::new(move |arguments: &Value, context: &dyn SessionContext| {
            let spec = deid_spec(arguments)?;
            let folders = context.folders();
            let output = folders.output().ok_or(NO_OUTPUT_FOLDER)?.to_path_buf();
            let output = folders
                .check(&output)
                .map_err(|error| format!("{error} Nothing was written."))?;
            if !output.is_dir() {
                return Err(format!(
                    "The output folder {} does not exist. Nothing was written.",
                    sigiledit_model::workspace::display_path(&output)
                ));
            }
            let target = deid_folder(&output);
            let target = folders
                .check(&target)
                .map_err(|error| format!("{error} Nothing was written."))?;
            let input = view.submit_deid(spec, target)?;
            // A headless run keeps its dry run, the files it is to write,
            // and then its change report, for its report (12.9).
            let journal = view.journal();
            if let Some(journal) = &journal {
                let (files, output) = (input.files.len(), input.output.clone());
                journal.update(|run| {
                    run.deids.push(crate::jobs::DeidRun {
                        files,
                        output,
                        written: None,
                        change_report: String::new(),
                        not_written: Vec::new(),
                    })
                });
            }
            let cancel = AtomicBool::new(false);
            let outcome = crate::deid_run::run(input, &sigiledit_save::StdSaveFs, &cancel);
            if let Some(journal) = &journal {
                super::headless::note_deid(journal, &outcome);
            }
            let outcome = outcome.map_err(|error| error.reason)?;
            Ok(with_envelope(&view, |envelope| {
                let path = |path: &Path| {
                    envelope.field(&[], &sigiledit_model::workspace::display_path(path))
                };
                let refused: Vec<Value> = outcome
                    .refused
                    .iter()
                    .map(|refused| {
                        json!({ "file": envelope.field(&[], &refused.name), "reason": refused.reason })
                    })
                    .collect();
                let notes: Vec<Value> = outcome
                    .notes
                    .iter()
                    .map(|note| envelope.field(&[], note))
                    .collect();
                envelope.result(json!({
                    "copies_written": outcome.written,
                    "output_folder": path(&outcome.output),
                    "report_json": path(&outcome.report_json),
                    "report_csv": path(&outcome.report_csv),
                    "not_written": refused,
                    "notes": notes,
                    "originals_changed": false,
                }))
            }))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_mcp::UNTRUSTED_NOTE;

    // @req-12.5 @req-12.6 @req-12.11 @unit: every RT and workflow tool says
    // tag values are untrusted, and takes no path argument: they name
    // files by file_id, and deidentify writes only where the settings say.
    #[test]
    fn every_rt_tool_says_tag_values_are_untrusted() {
        let mut registry = ToolRegistry::empty();
        register(&mut registry, Arc::new(AgentView::new()));
        assert_eq!(
            registry.names(),
            [
                "deidentify",
                "dry_run",
                "recolor_structure",
                "regenerate_uids",
                "rename_structure",
                "scale_mu",
                "set_beam_angle",
                "shift_isocenter",
            ]
        );
        for name in registry.names() {
            let tool = registry.get(name).unwrap();
            assert!(tool.description.ends_with(UNTRUSTED_NOTE), "{name}");
            assert!(tool.path_arguments.is_empty(), "{name}");
        }
    }

    // @req-12.5 @unit: each RT tool reads its arguments into the edit the
    // UI makes, beams and groups numbered from 1, and refuses arguments it
    // cannot read.
    #[test]
    fn rt_arguments_are_read_into_edits() {
        assert_eq!(
            angle_op(&json!({ "file_id": 2, "beam": 1, "angle": "couch", "value": 370 })),
            Ok(EditOp::SetAngle {
                file: FileId(2),
                beam: 0,
                angle: Angle::Couch,
                value: 370.0
            })
        );
        assert_eq!(
            angle_op(
                &json!({ "file_id": 2, "beam": 2, "angle": "gantry", "change": -20, "arc": "stop" })
            ),
            Ok(EditOp::EditArc {
                file: FileId(2),
                beam: 1,
                change: -20.0,
                choice: ArcChoice::Stop
            })
        );
        assert_eq!(
            angle_op(&json!({ "file_id": 2, "beam": 1, "angle": "gantry", "change": 10 })),
            Ok(EditOp::EditArc {
                file: FileId(2),
                beam: 0,
                change: 10.0,
                choice: ArcChoice::WholeArc
            })
        );
        assert_eq!(
            shift_op(&json!({ "file_id": 2, "x": 10, "y": -5, "z": 20 })),
            Ok(EditOp::ShiftIsocenter {
                file: FileId(2),
                offset: [10.0, -5.0, 20.0]
            })
        );
        assert_eq!(
            scale_op(&json!({ "file_id": 2, "target": 600, "group": 2 })),
            Ok(EditOp::ScaleMu {
                file: FileId(2),
                group: 1,
                mode: ScaleMode::Total(600.0)
            })
        );
        assert_eq!(
            scale_op(&json!({ "file_id": 2, "factor": 1.1 })),
            Ok(EditOp::ScaleMu {
                file: FileId(2),
                group: 0,
                mode: ScaleMode::Factor(1.1)
            })
        );
        assert_eq!(
            rename_op(&json!({ "file_id": 2, "roi_number": 1, "name": "PTV_7000" })),
            Ok(EditOp::RenameStructure {
                file: FileId(2),
                roi_number: "1".to_owned(),
                name: "PTV_7000".to_owned()
            })
        );
        assert_eq!(
            recolor_op(&json!({ "file_id": 2, "roi_number": "1", "color": [0, 128, 255] })),
            Ok(EditOp::RecolorStructure {
                file: FileId(2),
                roi_number: "1".to_owned(),
                color: [0, 128, 255]
            })
        );
        assert_eq!(
            regenerate_op(&json!({ "file_ids": [1, 2], "kinds": ["sop", "frame"] })),
            Ok(EditOp::RegenerateUids {
                files: vec![FileId(1), FileId(2)],
                kinds: UidKinds {
                    sop: true,
                    frame: true,
                    ..UidKinds::default()
                }
            })
        );
        for (read, bad) in [
            (
                angle_op as ReadOp,
                json!({ "file_id": 2, "beam": 0, "angle": "gantry", "value": 1 }),
            ),
            (
                angle_op,
                json!({ "file_id": 2, "beam": 1, "angle": "roll", "value": 1 }),
            ),
            (
                angle_op,
                json!({ "file_id": 2, "beam": 1, "angle": "couch", "change": 1 }),
            ),
            (
                angle_op,
                json!({ "file_id": 2, "beam": 1, "angle": "gantry", "value": 1, "change": 1 }),
            ),
            (
                angle_op,
                json!({ "file_id": 2, "beam": 1, "angle": "gantry", "value": 1, "arc": "start" }),
            ),
            (shift_op, json!({ "file_id": 2, "x": 1, "y": 2 })),
            (shift_op, json!({ "file_id": 2, "x": "a", "y": 2, "z": 3 })),
            (scale_op, json!({ "file_id": 2, "factor": 1, "target": 2 })),
            (scale_op, json!({ "file_id": 2 })),
            (rename_op, json!({ "file_id": 2, "name": "A" })),
            (
                recolor_op,
                json!({ "file_id": 2, "roi_number": 1, "color": [1, 2] }),
            ),
            (regenerate_op, json!({ "file_ids": [], "kinds": ["sop"] })),
            (regenerate_op, json!({ "file_ids": [1], "kinds": [] })),
            (
                regenerate_op,
                json!({ "file_ids": [1], "kinds": ["patient"] }),
            ),
        ] {
            assert!(read(&bad).is_err(), "{bad}");
        }
        // A channel out of range is refused with the dialog's own message.
        assert_eq!(
            recolor_op(&json!({ "file_id": 2, "roi_number": 1, "color": [0, 300, 0] })),
            Err("Enter a whole number from 0 to 255 for green.".to_owned())
        );
    }

    // @req-12.6 @unit: deidentify reads the patient or its files, the
    // options by name, the offset and the values by tag or keyword.
    #[test]
    fn deidentify_arguments_are_read() {
        let spec = deid_spec(&json!({
            "patient": 0,
            "options": ["retain_longitudinal_modified_dates", "clean_descriptors"],
            "regenerate_uids": true,
            "date_offset": -30,
            "values": { "PatientID": "PT03", "(0010,0010)": "STUDY01^PT03" },
        }))
        .unwrap();
        assert_eq!(spec.patient, Some(0));
        assert_eq!(spec.files, None);
        assert_eq!(
            spec.options,
            [
                DeidOption::RetainLongitudinalModifiedDates,
                DeidOption::CleanDescriptors
            ]
        );
        assert!(spec.regenerate);
        assert_eq!(spec.offset.as_deref(), Some("-30"));
        assert!(spec.values.contains(&(0x0010_0020, "PT03".to_owned())));
        assert!(
            spec.values
                .contains(&(0x0010_0010, "STUDY01^PT03".to_owned()))
        );
        for bad in [
            json!({}),
            json!({ "patient": 0, "file_ids": [1] }),
            json!({ "patient": 0, "options": ["retain_safe_private"] }),
            json!({ "patient": 0, "values": { "NotAKeyword": "x" } }),
            json!({ "patient": 0, "regenerate_uids": "yes" }),
        ] {
            assert!(deid_spec(&bad).is_err(), "{bad}");
        }
    }

    use crate::Session;
    use crate::agent::edit_tools::tests::{id, last, ran, run};
    use crate::agent::tools::tests::{OWN_KEYS, assert_file_values_marked, connected};
    use crate::test_support::{SessionDir, open_session};
    use sigiledit_mcp::AgentFolders;
    use sigiledit_model::{
        AngleError, CommandKind, IsocenterError, MuError, Source, StructureEditError,
    };
    use slint::Model as _;
    use test_corpus::{DEFAULT_SEED, PHOTON_PLAN};

    /// The structure session, written to a folder of its own: the photon
    /// plan with its arc, its dose, the ion plan and the labelled structure
    /// set.
    fn rt_dir(test: &str) -> SessionDir {
        SessionDir::with_files(test, test_corpus::structure_session(DEFAULT_SEED))
    }

    /// A session of the user's own on the same folder, with no agent.
    fn twin(dir: &SessionDir) -> Session {
        let session = open_session(std::rc::Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        session
    }

    /// Clicks the patient tree's row of the file `name` of `session`.
    fn select(session: &Session, name: &str) {
        let file = name.rsplit('/').next().unwrap();
        let index = session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible.starts_with(file))
            .unwrap_or_else(|| panic!("a tree row {file:?}"))
            .index;
        session.window().invoke_tree_row_clicked(index);
    }

    /// The agent's latest command is the user's latest one: the same kind,
    /// title, lines and changes; from the agent named with `tool`, and from
    /// the user named with none. Its card shows the AGENT badge and tool.
    fn same_command(agent: &Session, user: &Session, tool: &str) {
        let a = agent.workspace().pending().last().unwrap().clone();
        let u = user.workspace().pending().last().unwrap().clone();
        assert_eq!(a.kind, u.kind, "{tool}");
        assert_eq!(a.description.title, u.description.title, "{tool}");
        assert_eq!(a.description.lines, u.description.lines, "{tool}");
        assert_eq!(a.changes, u.changes, "{tool}");
        assert_eq!((a.source, u.source), (Source::Agent, Source::User));
        assert_eq!((a.tool.as_deref(), u.tool.as_deref()), (Some(tool), None));
        let card = agent.window().get_pending_cards().row_data(0).unwrap();
        assert_eq!((card.badge.as_str(), card.tool.as_str()), ("AGENT", tool));
    }

    /// One undo takes the agent's command away, and one redo puts it back.
    fn undoes_as_one(session: &Session) {
        let count = session.workspace().pending().len();
        let files: Vec<_> = session
            .workspace()
            .files()
            .iter()
            .map(|o| o.file.clone())
            .collect();
        assert!(session.undo());
        assert_eq!(session.workspace().pending().len(), count - 1);
        assert!(session.redo());
        assert_eq!(session.workspace().pending().len(), count);
        let again: Vec<_> = session
            .workspace()
            .files()
            .iter()
            .map(|o| o.file.clone())
            .collect();
        assert_eq!(files, again);
    }

    /// Every file of the folder, by path, with its bytes.
    fn disk(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let bytes = std::fs::read(&path).unwrap();
                    files.push((path, bytes));
                }
            }
        }
        files.sort();
        files
    }

    // @req-12.5 @req-12.2 @req-12.8 @req-5.7 @unit: set_beam_angle makes
    // the plan view's command, from the agent and named with the tool; on
    // an arc's gantry, the arc dialog's, the same as the dialog's to the
    // byte. It refuses what the UI refuses, with the UI's words; the file on
    // disk is unchanged; the plan's dose is flagged; it undoes as one.
    #[test]
    fn set_beam_angle_makes_the_plan_views_commands() {
        let dir = rt_dir("agent-rt-angle");
        let (session, tools) = connected(&dir);
        let plan = id(&session, "photon.dcm");
        let on_disk = disk(&dir.path("patient"));

        let data = ran(
            &session,
            &tools,
            "set_beam_angle",
            json!({ "file_id": plan, "beam": 2, "angle": "couch", "value": 5 }),
        );
        assert_eq!(
            last(&session),
            (
                CommandKind::SetAngle,
                Source::Agent,
                Some("set_beam_angle".to_owned())
            )
        );
        assert_eq!(data["tool"], "set_beam_angle");
        assert_eq!(data["written_to_disk"], false);
        assert_file_values_marked(&data, OWN_KEYS);
        let mut expected = session.workspace().clone();
        expected.undo().unwrap();
        let command = expected
            .set_angle(FileId(plan), 1, Angle::Couch, 5.0, Source::User)
            .unwrap()
            .clone();
        let made = session.workspace().pending().last().unwrap().clone();
        assert_eq!(made.changes, command.changes);
        assert_eq!(made.description.title, command.description.title);
        assert!(
            !crate::save_dialog::stale_doses(&session.workspace()).is_empty(),
            "the plan's dose is flagged"
        );
        undoes_as_one(&session);

        // The arc: the dialog's own command, through the dialog.
        ran(
            &session,
            &tools,
            "set_beam_angle",
            json!({ "file_id": plan, "beam": 1, "angle": "gantry", "change": -9, "arc": "stop" }),
        );
        let user = twin(&dir);
        let window = user.window();
        select(&user, PHOTON_PLAN);
        window.invoke_plan_row_toggled(0);
        let row = window
            .get_plan_rows()
            .iter()
            .find(|row| row.title == "CP 5")
            .unwrap()
            .index;
        window.invoke_plan_angle_clicked(row, 0);
        window.invoke_arc_edit_choice_chosen(2);
        window.invoke_arc_edit_value_edited("-9".into());
        window.invoke_arc_edit_confirmed();
        same_command(&session, &user, "set_beam_angle");
        undoes_as_one(&session);

        // Refusals, with the UI's words, and nothing changed.
        let pending = session.workspace().pending().len();
        let ion = id(&session, "ion.dcm");
        for (arguments, refusal) in [
            (
                json!({ "file_id": plan, "beam": 1, "angle": "gantry", "value": 10 }),
                AngleError::IsAnArc.to_string(),
            ),
            (
                json!({ "file_id": ion, "beam": 1, "angle": "couch", "value": 10 }),
                AngleError::NotPhotonOrElectron.to_string(),
            ),
            (
                json!({ "file_id": plan, "beam": 9, "angle": "couch", "value": 10 }),
                AngleError::NoSuchBeam.to_string(),
            ),
        ] {
            let error = run(&session, &tools, "set_beam_angle", arguments).unwrap_err();
            assert_eq!(error, refusal);
        }
        assert_eq!(session.workspace().pending().len(), pending);
        assert_eq!(disk(&dir.path("patient")), on_disk, "nothing written");
    }

    // @req-12.5 @req-12.2 @req-5.8 @unit: shift_isocenter makes the Shift
    // isocenter dialog's command, refuses a zero shift and an ion plan as
    // it does, and flags the plan's dose.
    #[test]
    fn shift_isocenter_makes_the_dialogs_command() {
        let dir = rt_dir("agent-rt-shift");
        let (session, tools) = connected(&dir);
        let plan = id(&session, "photon.dcm");
        let data = ran(
            &session,
            &tools,
            "shift_isocenter",
            json!({ "file_id": plan, "x": 10, "y": -5, "z": 20 }),
        );
        assert_file_values_marked(&data, OWN_KEYS);
        assert_eq!(
            data["title"]["masked"], true,
            "the title quotes the plan label"
        );
        let user = twin(&dir);
        let window = user.window();
        select(&user, PHOTON_PLAN);
        window.invoke_shift_isocenter_requested();
        window.invoke_shift_isocenter_edited(0, "10".into());
        window.invoke_shift_isocenter_edited(1, "-5".into());
        window.invoke_shift_isocenter_edited(2, "20".into());
        window.invoke_shift_isocenter_confirmed();
        same_command(&session, &user, "shift_isocenter");
        assert!(!crate::save_dialog::stale_doses(&session.workspace()).is_empty());
        undoes_as_one(&session);
        let error = run(
            &session,
            &tools,
            "shift_isocenter",
            json!({ "file_id": plan, "x": 0, "y": 0, "z": 0 }),
        )
        .unwrap_err();
        assert_eq!(error, IsocenterError::ZeroShift.to_string());
        let ion = id(&session, "ion.dcm");
        assert!(
            run(
                &session,
                &tools,
                "shift_isocenter",
                json!({ "file_id": ion, "x": 1, "y": 0, "z": 0 })
            )
            .is_err()
        );
        assert_eq!(session.workspace().pending().len(), 1);
    }

    // @req-12.5 @req-12.2 @req-5.7 @unit: scale_mu makes the Scale MU
    // dialog's command, to a target as by a factor, and refuses a factor of
    // 0 with the dialog's words.
    #[test]
    fn scale_mu_makes_the_dialogs_command() {
        let dir = rt_dir("agent-rt-mu");
        let (session, tools) = connected(&dir);
        let plan = id(&session, "photon.dcm");
        let data = ran(
            &session,
            &tools,
            "scale_mu",
            json!({ "file_id": plan, "target": 700 }),
        );
        assert_file_values_marked(&data, OWN_KEYS);
        let user = twin(&dir);
        let window = user.window();
        select(&user, PHOTON_PLAN);
        window.invoke_scale_mu_requested();
        window.invoke_scale_mu_mode_chosen(true);
        window.invoke_scale_mu_value_edited("700".into());
        window.invoke_scale_mu_confirmed();
        same_command(&session, &user, "scale_mu");
        assert!(!crate::save_dialog::stale_doses(&session.workspace()).is_empty());
        undoes_as_one(&session);
        let error = run(
            &session,
            &tools,
            "scale_mu",
            json!({ "file_id": plan, "factor": 0 }),
        )
        .unwrap_err();
        assert_eq!(error, MuError::BadFactor.to_string());
        assert_eq!(session.workspace().pending().len(), 1);
    }

    // @req-12.5 @req-12.2 @req-12.11 @unit: rename_structure makes the
    // Rename dialog's command; a name too long for the label says, in
    // words and as file content, that the label is kept; the title, which
    // quotes the structure's name, is masked.
    #[test]
    fn rename_structure_makes_the_dialogs_command() {
        let dir = rt_dir("agent-rt-rename");
        let (session, tools) = connected(&dir);
        let set = id(&session, "rtstruct-01.dcm");
        let data = ran(
            &session,
            &tools,
            "rename_structure",
            json!({ "file_id": set, "roi_number": 1, "name": "PTV_7000" }),
        );
        assert_file_values_marked(&data, OWN_KEYS);
        assert_eq!(data["title"]["masked"], true);
        assert!(data.get("notes").is_none(), "the label follows");
        let user = twin(&dir);
        user.rename_structure(FileId(set), "1", "PTV_7000", Source::User)
            .unwrap();
        same_command(&session, &user, "rename_structure");
        undoes_as_one(&session);

        // Over 16 characters: the label is kept, and the agent is told.
        session.agent().confirm_unmask();
        let long = "PTV_HIGH_RISK_70GY";
        let data = ran(
            &session,
            &tools,
            "rename_structure",
            json!({ "file_id": set, "roi_number": "1", "name": long }),
        );
        let note = &data["notes"][0];
        assert_eq!(note["source"], "file_content");
        assert_eq!(
            note["value"],
            "ROI Observation Label keeps \"PTV_7000\": a label holds at most 16 characters"
        );
        // A name over the limit is refused with the dialog's words.
        let error = run(
            &session,
            &tools,
            "rename_structure",
            json!({ "file_id": set, "roi_number": 1, "name": "A".repeat(65) }),
        )
        .unwrap_err();
        assert_eq!(error, StructureEditError::NameTooLong(65).to_string());
    }

    // @req-12.5 @req-12.2 @unit: recolor_structure makes Change color's
    // command, and refuses a channel out of range with its words.
    #[test]
    fn recolor_structure_makes_the_dialogs_command() {
        let dir = rt_dir("agent-rt-recolor");
        let (session, tools) = connected(&dir);
        let set = id(&session, "rtstruct-01.dcm");
        let data = ran(
            &session,
            &tools,
            "recolor_structure",
            json!({ "file_id": set, "roi_number": 1, "color": [0, 128, 255] }),
        );
        assert_file_values_marked(&data, OWN_KEYS);
        let user = twin(&dir);
        user.recolor_structure(FileId(set), "1", [0, 128, 255], Source::User)
            .unwrap();
        same_command(&session, &user, "recolor_structure");
        undoes_as_one(&session);
        let error = run(
            &session,
            &tools,
            "recolor_structure",
            json!({ "file_id": set, "roi_number": 1, "color": [256, 0, 0] }),
        )
        .unwrap_err();
        assert_eq!(error, "Enter a whole number from 0 to 255 for red.");
        let error = run(
            &session,
            &tools,
            "recolor_structure",
            json!({ "file_id": set, "roi_number": 1, "color": [0, 128, 255] }),
        )
        .unwrap_err();
        assert_eq!(error, StructureEditError::SameColor.to_string());
    }

    // @req-12.6 @req-6.1 @req-12.2 @unit: regenerate_uids regenerates the
    // files' UIDs with their references as one command from the agent, as
    // the dialog does by default: the same kind and the same lines but for
    // the new values; a file not open is refused.
    #[test]
    fn regenerate_uids_makes_the_dialogs_command() {
        let dir = rt_dir("agent-rt-regenerate");
        let (session, tools) = connected(&dir);
        let plan = id(&session, "photon.dcm");
        let data = ran(
            &session,
            &tools,
            "regenerate_uids",
            json!({ "file_ids": [plan], "kinds": ["sop"] }),
        );
        assert_file_values_marked(&data, &[OWN_KEYS, &["title"]].concat());
        let made = session.workspace().pending().last().unwrap().clone();
        assert_eq!(
            (made.kind, made.source, made.tool.as_deref()),
            (
                CommandKind::RegenerateUids,
                Source::Agent,
                Some("regenerate_uids")
            )
        );
        let mut user = session.workspace().clone();
        user.undo().unwrap();
        let expected = user
            .regenerate_uids(
                &[FileId(plan)],
                UidKinds {
                    sop: true,
                    ..UidKinds::default()
                },
                &Default::default(),
                &Default::default(),
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(made.description.title, expected.description.title);
        let labels = |c: &sigiledit_model::Command| {
            c.description
                .lines
                .iter()
                .map(|l| l.label.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&made), labels(&expected));
        undoes_as_one(&session);
        let error = run(
            &session,
            &tools,
            "regenerate_uids",
            json!({ "file_ids": [9_999], "kinds": ["sop"] }),
        )
        .unwrap_err();
        assert!(error.starts_with("Can't regenerate:"), "{error}");
    }

    // @req-12.6 @req-9.4 @unit: dry_run reports what a save would do and
    // changes nothing: the revision, the pending commands and the disk are
    // the same after it, with a regeneration asked for too.
    #[test]
    fn dry_run_stages_nothing() {
        let dir = rt_dir("agent-rt-dry-run");
        let (session, tools) = connected(&dir);
        let plan = id(&session, "photon.dcm");
        ran(
            &session,
            &tools,
            "set_beam_angle",
            json!({ "file_id": plan, "beam": 2, "angle": "couch", "value": 5 }),
        );
        let revision = session.workspace().revision();
        let on_disk = disk(&dir.path("patient"));
        let own = [
            OWN_KEYS,
            &[
                "status",
                "change",
                "files_written",
                "tags_changed",
                "stale_dose",
                "agent_note",
            ],
        ]
        .concat();
        let report = ran(&session, &tools, "dry_run", json!({}));
        assert_file_values_marked(&report, &own);
        assert_eq!(report["files_written"], 1);
        assert_eq!(report["stale_dose"], 1, "the plan's dose");
        assert_eq!(report["staged"], false);
        let regenerated = ran(
            &session,
            &tools,
            "dry_run",
            json!({ "regenerate_uids": { "file_ids": [plan], "kinds": ["sop"] } }),
        );
        assert_file_values_marked(&regenerated, &own);
        assert!(regenerated["tags_changed"].as_u64() > report["tags_changed"].as_u64());
        assert_eq!(session.workspace().revision(), revision);
        assert_eq!(session.workspace().pending().len(), 1);
        assert_eq!(disk(&dir.path("patient")), on_disk);
    }

    /// A context whose agent and output folders are `folders`.
    struct Folders(AgentFolders);

    impl SessionContext for Folders {
        fn kind(&self) -> sigiledit_mcp::SessionKind {
            sigiledit_mcp::SessionKind::Windowed
        }
        fn access_on(&self) -> bool {
            true
        }
        fn knows_client(&self, _: &str) -> bool {
            true
        }
        fn folders(&self) -> AgentFolders {
            self.0.clone()
        }
    }

    /// Calls `deidentify` with `arguments` and the output folder `output`,
    /// on a thread of its own, as the event loop would take its request.
    fn deidentify(
        session: &Session,
        tools: &ToolRegistry,
        output: Option<PathBuf>,
        arguments: Value,
    ) -> Result<Value, String> {
        let tool = tools.get("deidentify").unwrap().clone();
        let context = Folders(AgentFolders::from_parts([], output));
        let running = std::thread::spawn(move || (tool.run)(&arguments, &context));
        loop {
            session.agent().take_events();
            if running.is_finished() {
                return running.join().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    // @req-12.6 @req-7.2 @req-12.10 @unit: deidentify writes the copies and
    // their report only inside the output folder, never the replacement
    // values into its result, and leaves the open files and the originals
    // as they were.
    #[test]
    fn deidentify_writes_only_into_the_output_folder() {
        let dir = rt_dir("agent-rt-deid");
        let (session, tools) = connected(&dir);
        let out = dir.path("agent-out");
        std::fs::create_dir_all(&out).unwrap();
        let originals = disk(&dir.path("patient"));
        let revision = session.workspace().revision();
        let result = deidentify(
            &session,
            &tools,
            Some(out.clone()),
            json!({
                "patient": 0,
                "options": ["retain_longitudinal_modified_dates"],
                "date_offset": -30,
                "values": { "PatientID": "SECRETPT99", "PatientName": "SECRET^NAME" },
            }),
        )
        .unwrap();
        let text = result.to_string();
        assert!(
            !text.contains("SECRETPT99") && !text.contains("SECRET^NAME"),
            "{text}"
        );
        let data = &result["structuredContent"]["data"];
        assert!(data["copies_written"].as_u64().unwrap() > 0, "{data}");
        assert_file_values_marked(data, &[OWN_KEYS, &["copies_written", "reason"]].concat());
        // Everything it wrote is inside the output folder.
        let mut top: Vec<String> = std::fs::read_dir(dir.path(""))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        top.sort();
        assert_eq!(top, ["agent-out", "patient"]);
        let written = disk(&out);
        assert!(
            written
                .iter()
                .any(|(path, _)| path.extension().is_some_and(|e| e == "dcm"))
        );
        assert!(written.iter().all(|(path, _)| path.starts_with(&out)));
        assert!(
            written
                .iter()
                .any(|(path, bytes)| path.extension().is_some_and(|e| e == "dcm")
                    && bytes.windows(10).any(|w| w == b"SECRETPT99")),
            "the value typed is in the copies"
        );
        assert_eq!(disk(&dir.path("patient")), originals, "originals untouched");
        assert_eq!(session.workspace().revision(), revision);
        assert!(session.workspace().pending().is_empty());
    }

    // @req-12.6 @req-12.10 @unit: with no output folder set, or one the
    // agent folders' check refuses, deidentify writes nothing and says why;
    // so does a value the dialog would mark.
    #[test]
    fn deidentify_is_refused_without_an_output_folder() {
        let dir = rt_dir("agent-rt-deid-refused");
        let (session, tools) = connected(&dir);
        let before = disk(&dir.path(""));
        let error = deidentify(&session, &tools, None, json!({ "patient": 0 })).unwrap_err();
        assert_eq!(error, NO_OUTPUT_FOLDER);
        let missing = dir.path("not-there");
        let error = deidentify(
            &session,
            &tools,
            Some(missing.clone()),
            json!({ "patient": 0 }),
        )
        .unwrap_err();
        assert!(error.contains("outside the agent folders"), "{error}");
        assert!(!missing.exists());
        let out = dir.path("agent-out");
        std::fs::create_dir_all(&out).unwrap();
        let error = deidentify(
            &session,
            &tools,
            Some(out.clone()),
            json!({ "patient": 0, "values": { "PatientBirthDate": "not a date" } }),
        )
        .unwrap_err();
        assert!(error.contains("(0010,0030)"), "{error}");
        assert!(!error.contains("not a date"), "{error}");
        let error =
            deidentify(&session, &tools, Some(out.clone()), json!({ "patient": 9 })).unwrap_err();
        assert!(error.contains("No patient 9"), "{error}");
        assert!(disk(&out).is_empty(), "nothing written");
        assert_eq!(
            disk(&dir.path(""))
                .into_iter()
                .filter(|(p, _)| !p.starts_with(&out))
                .collect::<Vec<_>>(),
            before
        );
    }

    // @req-12.8 @unit: the change log of a save marks every row of an RT
    // tool's command as from the agent, with the tool's name.
    #[test]
    fn the_change_log_names_the_rt_tool() {
        let dir = rt_dir("agent-rt-change-log");
        let (session, tools) = connected(&dir);
        let plan = id(&session, "photon.dcm");
        ran(
            &session,
            &tools,
            "shift_isocenter",
            json!({ "file_id": plan, "x": 1, "y": 2, "z": 3 }),
        );
        let lines = session.workspace().pending()[0].description.lines.len();
        let plan = sigiledit_save::plan(
            &session.workspace(),
            &sigiledit_save::SaveOptions::new("2026-12-10"),
            &sigiledit_save::StdSaveFs,
        );
        assert_eq!(plan.change_log.len(), lines);
        assert!(lines > 1, "every beam's isocenter");
        for row in &plan.change_log {
            assert_eq!(row.tool, "shift_isocenter");
            assert_eq!(row.source, Source::Agent.label());
        }
    }
}
