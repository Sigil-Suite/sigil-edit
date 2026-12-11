// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The change log (requirement 9.5): one row per changed tag of a save,
//! with the file, the tag, its old and new value, who made the change
//! (*You* or *Agent*), the command that made it, whether it was written
//! against a warning and, for an agent's edit, the tool that made it
//! (12.8).
//!
//! - **Rows** are worked out when the save is planned ([`rows`]), from the
//!   pending commands, oldest first, and each command's lines: so a value
//!   reads as pending changes shows it. A change in a file the save does
//!   not write, a copy skipped, has no row.
//! - **Values.** An added element or item has an empty old value, and a
//!   deleted one an empty new value. An item move reads *item 2* → *item
//!   3*.
//! - **The file** is the file written: the opened file in place, the copy
//!   as copies.
//! - **Written** with every save ([`write_change_log`]): as JSON to the
//!   file the app gives, in its own data folder and as private as the
//!   journal; and, when the plan says so, exported as `changelog.csv` and
//!   `changelog.json` beside the save, never over a file already there.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sigiledit_model::tags::rows::tag_text;
use sigiledit_model::text::spreadsheet_safe;
use sigiledit_model::workspace::display_path;
use sigiledit_model::{Change, Command, CommandKind, FileId, Workspace};

use crate::fs::SaveFs;
use crate::plan::{Action, PlanEntry, SaveMode, SavePlan};

/// The version of the change log's JSON this build writes.
pub const CHANGE_LOG_VERSION: u32 = 1;

/// The CSV's header row.
pub const CSV_HEADER: [&str; 8] = [
    "File",
    "Tag",
    "Old value",
    "New value",
    "Source",
    "Action",
    "Override",
    "Tool",
];

/// One changed tag.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeLogRow {
    /// The file written, as the app shows its path.
    pub file: String,
    /// The tag and the element's name, with its item place: *(0008,103E)
    /// Series Description*.
    pub tag: String,
    /// The value before; empty for an addition.
    pub old: String,
    /// The value after; empty for a deletion.
    pub new: String,
    /// Who made the change: *You* or *Agent*.
    pub source: String,
    /// The command that made it: *edit*, *bulk edit* and so on
    /// ([`action_label`]).
    pub action: String,
    /// Whether it was written against a warning.
    #[serde(rename = "override")]
    pub overridden: bool,
    /// The agent tool that made it (12.8), such as `set_element`; empty
    /// for the user's own edits. Logs written before tools were named have
    /// none, and still read.
    #[serde(default)]
    pub tool: String,
    /// The element's name alone, which the dry run groups a file's rows
    /// by. Not part of the log.
    #[serde(skip)]
    pub name: String,
}

/// A save's change log, as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeLog {
    /// [`CHANGE_LOG_VERSION`].
    pub version: u32,
    /// When the save was made, as the app gives it.
    pub saved: String,
    /// *in place* or *copies*.
    pub mode: String,
    /// One per changed tag.
    pub rows: Vec<ChangeLogRow>,
}

/// The command `kind`, as the change log's *Action* names it.
pub fn action_label(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::SetValue => "edit",
        CommandKind::DeleteElement => "delete",
        CommandKind::SwitchToUtf8 => "switch to UTF-8",
        CommandKind::AddElement => "add",
        CommandKind::AddPrivateElement => "add private",
        CommandKind::ItemAdd => "add item",
        CommandKind::ItemRemove => "remove item",
        CommandKind::ItemMove => "move item",
        CommandKind::Paste => "paste",
        CommandKind::AddMissing => "add missing",
        CommandKind::BulkEdit => "bulk edit",
        CommandKind::FindReplace => "find and replace",
        CommandKind::MergePatients => "merge",
        CommandKind::SplitPatient => "split",
        CommandKind::MoveToPatient => "move to patient",
        CommandKind::FollowUid => "follow uid",
        CommandKind::RegenerateUids => "regenerate uids",
        CommandKind::ScaleMu => "scale mu",
        CommandKind::SetAngle => "set angle",
        CommandKind::EditArc => "edit arc",
        CommandKind::ShiftIsocenter => "shift isocenter",
        CommandKind::RenameStructure => "rename structure",
        CommandKind::RecolorStructure => "recolor structure",
    }
}

/// The change log of a save of `workspace`'s pending commands that writes
/// `entries`: one row per change in a file written, oldest first.
pub fn rows(workspace: &Workspace, entries: &[PlanEntry]) -> Vec<ChangeLogRow> {
    workspace
        .pending()
        .iter()
        .flat_map(|command| command_rows(command, entries))
        .collect()
}

/// The rows of one pending `command` of a save that writes `entries`: see
/// [`rows`].
pub(crate) fn command_rows(command: &Command, entries: &[PlanEntry]) -> Vec<ChangeLogRow> {
    let written = |file: FileId| {
        entries
            .iter()
            .find(|entry| entry.file == file && entry.action != Action::Skip)
    };
    let mut rows = Vec::new();
    for (change, line) in command.changes.iter().zip(&command.description.lines) {
        let Some(entry) = written(change.file()) else {
            continue;
        };
        let (old, new) = match change {
            Change::InsertElement { .. } | Change::InsertItem { .. } => {
                (String::new(), line.new.clone())
            }
            Change::RemoveElement { .. } | Change::RemoveItem { .. } => {
                (line.old.clone(), String::new())
            }
            Change::SetValue { .. } | Change::MoveItem { .. } => {
                (line.old.clone(), line.new.clone())
            }
        };
        rows.push(ChangeLogRow {
            file: display_path(&entry.target),
            tag: format!("{} {}", tag_text(change.path().tag), line.label),
            old,
            new,
            source: command.source.label().to_owned(),
            action: action_label(command.kind).to_owned(),
            overridden: change.overridden(),
            tool: command.tool.clone().unwrap_or_default(),
            name: line.name.clone(),
        });
    }
    rows
}

impl ChangeLog {
    /// The change log of `plan`, saved at `saved`.
    pub fn new(plan: &SavePlan, saved: &str) -> Self {
        ChangeLog {
            version: CHANGE_LOG_VERSION,
            saved: saved.to_owned(),
            mode: match plan.options.mode {
                SaveMode::InPlace => "in place",
                SaveMode::Copies => "copies",
            }
            .to_owned(),
            rows: plan.change_log.clone(),
        }
    }

    /// The log as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a change log always serialises")
    }

    /// A log read back from its JSON; an error, with the reason, when it is
    /// not a change log this build can read.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let log: ChangeLog = serde_json::from_str(json).map_err(|error| error.to_string())?;
        if log.version != CHANGE_LOG_VERSION {
            return Err(format!(
                "change log version {} is not supported",
                log.version
            ));
        }
        Ok(log)
    }

    /// The log as CSV, with [`CSV_HEADER`]; *Override* reads *yes* or *no*,
    /// and *Tool* is empty for the user's own edits.
    /// A cell a spreadsheet would take for a formula is made safe
    /// ([`spreadsheet_safe`]); the JSON keeps every value as it is.
    pub fn to_csv(&self) -> String {
        let mut out = csv::Writer::from_writer(Vec::new());
        let rows = self.rows.iter().map(|row| {
            [
                row.file.as_str(),
                row.tag.as_str(),
                row.old.as_str(),
                row.new.as_str(),
                row.source.as_str(),
                row.action.as_str(),
                if row.overridden { "yes" } else { "no" },
                row.tool.as_str(),
            ]
            .map(spreadsheet_safe)
        });
        for record in std::iter::once(CSV_HEADER.map(String::from)).chain(rows) {
            out.write_record(record)
                .expect("writing to memory cannot fail");
        }
        let bytes = out.into_inner().expect("writing to memory cannot fail");
        String::from_utf8(bytes).expect("every field is text")
    }

    /// Writes the log as `csv` and `json`, each a new file: one already
    /// there is never overwritten. Creates their folder when it is missing.
    pub fn export(&self, csv: &Path, json: &Path, fs: &dyn SaveFs) -> Result<(), String> {
        let failed =
            |path: &Path, error: std::io::Error| format!("{}: {error}", display_path(path));
        if let Some(folder) = csv.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            fs.create_dir_all(folder)
                .map_err(|error| failed(folder, error))?;
        }
        fs.write_new(csv, self.to_csv().as_bytes())
            .map_err(|error| failed(csv, error))?;
        fs.write_new(json, self.to_json().as_bytes())
            .map_err(|error| failed(json, error))
    }
}

/// Writes `log`, `plan`'s change log, once `plan` is saved: as JSON to
/// `data_file`, when the app keeps one, as private as the journal; then,
/// when the plan says so, exported as CSV and JSON. Stops at the first
/// failure and says which file and why.
pub fn write_change_log(
    plan: &SavePlan,
    log: &ChangeLog,
    data_file: Option<&Path>,
    fs: &dyn SaveFs,
) -> Result<(), String> {
    if let Some(path) = data_file {
        fs.write_private(path, log.to_json().as_bytes())
            .map_err(|error| format!("{}: {error}", display_path(path)))?;
    }
    if let Some((csv, json)) = &plan.change_log_export {
        log.export(csv, json, fs)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{ClashPolicy, Layout, SaveOptions, plan};
    use crate::test_disk::{Op, opened};
    use sigiledit_dicom::{Element, ElementPath, Length, Value};
    use sigiledit_model::{Edit, Source};
    use std::path::PathBuf;

    const INSTITUTION_NAME: u32 = 0x0008_0080;
    const ACCESSION_NUMBER: u32 = 0x0008_0050;
    const OPERATORS_NAME: u32 = 0x0008_1070;
    const REFERENCED_IMAGE_SEQUENCE: u32 = 0x0008_1140;

    fn date() -> SaveOptions {
        SaveOptions::new("2026-12-07")
    }

    /// The open file at `/p/‹parts›`.
    fn id(workspace: &Workspace, parts: &[&str]) -> FileId {
        let path = parts
            .iter()
            .fold(PathBuf::from("/p"), |path, part| path.join(part));
        workspace
            .files()
            .iter()
            .find(|open| open.location == sigiledit_model::Location::Disk(path.clone()))
            .expect("the file is open")
            .id
    }

    fn apply(workspace: &mut Workspace, kind: CommandKind, edits: Vec<Edit>, source: Source) {
        workspace.apply(kind, edits, source).unwrap();
    }

    /// A new element `tag` of `vr` for `file`, holding `value`.
    fn new_element(
        workspace: &Workspace,
        file: FileId,
        tag: u32,
        vr: &str,
        value: &str,
    ) -> Element {
        let mut element = workspace
            .add_target(file, None)
            .unwrap()
            .new_element(tag, vr);
        if !value.is_empty() {
            element.length = Length::Defined(value.len() as u32);
            element.value = Value::Bytes(value.as_bytes().to_vec());
        }
        element
    }

    // @req-6.2 @req-6.5 @unit: with new SOP Instance UIDs, each edited
    // file's new UID, its Media Storage SOP Instance UID and each reference
    // updated are rows of their own, after the edits, with the values the
    // save writes.
    #[test]
    fn new_uids_and_the_references_updated_are_rows() {
        let (disk, mut workspace) = opened();
        let ct = crate::test_disk::set(&mut workspace, &["ct/ct-001.dcm"])[0];
        let old = sop_uid(&workspace, ct);
        let options = SaveOptions {
            uids: crate::uids::UidChoice::NewSop,
            uid_seed: 77,
            ..date()
        };
        let prepared = crate::uids::prepare(&workspace, &options);
        let new = sop_uid(&prepared, ct);
        let plan = plan(&workspace, &options, &disk);
        let rows = &plan.change_log;
        assert_eq!(rows[0].tag, "(0008,0080) Institution Name");
        let uid_rows: Vec<(&str, &str, &str, &str)> = rows[1..]
            .iter()
            .map(|row| {
                (
                    row.tag.as_str(),
                    row.old.as_str(),
                    row.new.as_str(),
                    row.action.as_str(),
                )
            })
            .collect();
        assert!(uid_rows.contains(&(
            "(0008,0018) SOP Instance UID",
            old.as_str(),
            new.as_str(),
            "regenerate uids"
        )));
        assert!(uid_rows.contains(&(
            "(0002,0003) Media Storage SOP Instance UID",
            old.as_str(),
            new.as_str(),
            "regenerate uids"
        )));
        let ct_file = display_path(&plan.entries[0].target);
        let references: Vec<&ChangeLogRow> =
            rows.iter().filter(|row| row.file != ct_file).collect();
        assert!(!references.is_empty(), "the structure set's references");
        for row in references {
            assert!(row.tag.contains("Referenced SOP Instance UID"), "{row:?}");
            assert_eq!(
                (row.old.as_str(), row.new.as_str()),
                (old.as_str(), new.as_str())
            );
            assert_eq!(row.source, "You");
        }
        // The same plan, kept, has the edit alone.
        assert_eq!(
            super::super::plan::plan(&workspace, &date(), &disk)
                .change_log
                .len(),
            1
        );
    }

    /// The SOP Instance UID of `file`.
    fn sop_uid(workspace: &Workspace, file: FileId) -> String {
        match &workspace
            .get(file)
            .unwrap()
            .file
            .body
            .get(0x0008_0018)
            .unwrap()
            .value
        {
            Value::Bytes(bytes) => String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned(),
            other => panic!("not a value: {other:?}"),
        }
    }

    // @req-9.5: one row per changed tag, with file, tag, old, new, source,
    // action and override, an addition's old and a deletion's new empty.
    #[test]
    fn each_change_is_one_row_with_its_values_and_source() {
        let (disk, mut workspace) = opened();
        let ct = id(&workspace, &["ct", "ct-001.dcm"]);
        apply(
            &mut workspace,
            CommandKind::SetValue,
            vec![Edit::SetValue {
                file: ct,
                path: ElementPath::top(INSTITUTION_NAME),
                value: b"A, \"B\"".to_vec(),
                overridden: true,
            }],
            Source::User,
        );
        apply(
            &mut workspace,
            CommandKind::DeleteElement,
            vec![Edit::delete_element(ct, ElementPath::top(ACCESSION_NUMBER))],
            Source::Agent,
        );
        workspace.name_tool_of_last("delete_element");
        let element = new_element(&workspace, ct, OPERATORS_NAME, "PN", "OP");
        apply(
            &mut workspace,
            CommandKind::AddElement,
            vec![Edit::InsertElement {
                file: ct,
                path: ElementPath::top(OPERATORS_NAME),
                element,
            }],
            Source::User,
        );
        let plan = plan(&workspace, &date(), &disk);
        let file = display_path(&Path::new("/p").join("ct").join("ct-001.dcm"));
        let rows: Vec<_> = plan
            .change_log
            .iter()
            .map(|row| {
                (
                    row.file.as_str(),
                    row.tag.as_str(),
                    row.new.as_str(),
                    row.source.as_str(),
                    row.action.as_str(),
                    row.overridden,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (
                    file.as_str(),
                    "(0008,0080) Institution Name",
                    "A, \"B\"",
                    "You",
                    "edit",
                    true
                ),
                (
                    file.as_str(),
                    "(0008,0050) Accession Number",
                    "",
                    "Agent",
                    "delete",
                    false
                ),
                (
                    file.as_str(),
                    "(0008,1070) Operators' Name",
                    "OP",
                    "You",
                    "add",
                    false
                ),
            ]
        );
        assert!(!plan.change_log[0].old.is_empty(), "the value it had");
        assert_eq!(plan.change_log[2].old, "", "an addition has no old value");
        assert_eq!(plan.change_log[0].name, "Institution Name");
        assert_eq!(plan.agent_edits, 1);
        // @req-12.8: the agent's row names its tool; the user's name none.
        let tools: Vec<&str> = plan.change_log.iter().map(|r| r.tool.as_str()).collect();
        assert_eq!(tools, ["", "delete_element", ""]);
    }

    #[test]
    fn item_rows_read_as_items() {
        let (disk, mut workspace) = opened();
        let ct = id(&workspace, &["ct", "ct-001.dcm"]);
        let sequence = ElementPath::top(REFERENCED_IMAGE_SEQUENCE);
        let element = new_element(&workspace, ct, REFERENCED_IMAGE_SEQUENCE, "SQ", "");
        apply(
            &mut workspace,
            CommandKind::AddElement,
            vec![Edit::InsertElement {
                file: ct,
                path: sequence.clone(),
                element,
            }],
            Source::User,
        );
        for _ in 0..2 {
            apply(
                &mut workspace,
                CommandKind::ItemAdd,
                vec![Edit::InsertItem {
                    file: ct,
                    sequence: sequence.clone(),
                    index: 0,
                    item: sigiledit_model::items::empty_item(),
                }],
                Source::User,
            );
        }
        apply(
            &mut workspace,
            CommandKind::ItemMove,
            vec![Edit::MoveItem {
                file: ct,
                sequence: sequence.clone(),
                from: 0,
                to: 1,
            }],
            Source::User,
        );
        apply(
            &mut workspace,
            CommandKind::ItemRemove,
            vec![Edit::RemoveItem {
                file: ct,
                sequence,
                index: 1,
            }],
            Source::User,
        );
        let plan = plan(&workspace, &date(), &disk);
        let values: Vec<_> = plan.change_log[1..]
            .iter()
            .map(|row| (row.old.as_str(), row.new.as_str(), row.action.as_str()))
            .collect();
        assert_eq!(
            values,
            [
                ("", "item 1", "add item"),
                ("", "item 1", "add item"),
                ("item 1", "item 2", "move item"),
                ("item 2", "", "remove item"),
            ]
        );
        assert!(
            plan.change_log
                .iter()
                .all(|row| row.tag == "(0008,1140) Referenced Image Sequence")
        );
    }

    #[test]
    fn every_command_kind_has_an_action() {
        let kinds = [
            (CommandKind::SetValue, "edit"),
            (CommandKind::DeleteElement, "delete"),
            (CommandKind::SwitchToUtf8, "switch to UTF-8"),
            (CommandKind::AddElement, "add"),
            (CommandKind::AddPrivateElement, "add private"),
            (CommandKind::ItemAdd, "add item"),
            (CommandKind::ItemRemove, "remove item"),
            (CommandKind::ItemMove, "move item"),
            (CommandKind::Paste, "paste"),
            (CommandKind::AddMissing, "add missing"),
            (CommandKind::BulkEdit, "bulk edit"),
            (CommandKind::FindReplace, "find and replace"),
            (CommandKind::MergePatients, "merge"),
            (CommandKind::SplitPatient, "split"),
            (CommandKind::MoveToPatient, "move to patient"),
            (CommandKind::FollowUid, "follow uid"),
            (CommandKind::RegenerateUids, "regenerate uids"),
            (CommandKind::ScaleMu, "scale mu"),
            (CommandKind::SetAngle, "set angle"),
            (CommandKind::EditArc, "edit arc"),
            (CommandKind::ShiftIsocenter, "shift isocenter"),
            (CommandKind::RenameStructure, "rename structure"),
            (CommandKind::RecolorStructure, "recolor structure"),
        ];
        for (kind, label) in kinds {
            assert_eq!(action_label(kind), label);
        }
    }

    fn row(file: &str, old: &str, new: &str, overridden: bool) -> ChangeLogRow {
        ChangeLogRow {
            file: file.to_owned(),
            tag: "(0008,0080) Institution Name".to_owned(),
            old: old.to_owned(),
            new: new.to_owned(),
            source: "You".to_owned(),
            action: "edit".to_owned(),
            overridden,
            tool: String::new(),
            name: String::new(),
        }
    }

    #[test]
    fn the_csv_quotes_commas_and_quotes_and_the_json_round_trips() {
        let log = ChangeLog {
            version: CHANGE_LOG_VERSION,
            saved: "2026-12-07 14:02:00".to_owned(),
            mode: "in place".to_owned(),
            rows: vec![
                row("a.dcm", "A, B", "say \"hi\"", true),
                ChangeLogRow {
                    source: "Agent".to_owned(),
                    tool: "set_element".to_owned(),
                    ..row("b.dcm", "", "new", false)
                },
            ],
        };
        assert_eq!(
            log.to_csv(),
            "File,Tag,Old value,New value,Source,Action,Override,Tool\n\
             a.dcm,\"(0008,0080) Institution Name\",\"A, B\",\"say \"\"hi\"\"\",You,edit,yes,\n\
             b.dcm,\"(0008,0080) Institution Name\",,new,Agent,edit,no,set_element\n"
        );
        let json = log.to_json();
        assert!(json.contains("\"override\": true"), "{json}");
        assert!(!json.contains("\"name\""), "{json}");
        assert!(json.contains("\"tool\": \"set_element\""), "{json}");
        assert_eq!(ChangeLog::from_json(&json), Ok(log.clone()));
        // A log written before tools were named still reads, naming none.
        let older = json
            .replace(",\n      \"tool\": \"\"", "")
            .replace(",\n      \"tool\": \"set_element\"", "");
        assert!(!older.contains("tool"), "{older}");
        let read = ChangeLog::from_json(&older).unwrap();
        assert!(read.rows.iter().all(|row| row.tool.is_empty()));
        assert!(ChangeLog::from_json("{}").is_err());
        let newer = json.replacen("\"version\": 1", "\"version\": 2", 1);
        assert!(
            ChangeLog::from_json(&newer)
                .unwrap_err()
                .contains("version 2")
        );
    }

    // A value from a file that a spreadsheet would run as a formula is
    // text in the CSV, and as it is in the JSON.
    #[test]
    fn a_cell_a_spreadsheet_takes_for_a_formula_is_text_in_the_csv() {
        let log = ChangeLog {
            version: CHANGE_LOG_VERSION,
            saved: "2026-12-07 14:02:00".to_owned(),
            mode: "in place".to_owned(),
            rows: vec![
                row("=a.dcm", "=1+1", "+cmd", false),
                row("b.dcm", "-2.5", "@SUM(A1)", false),
                row("c.dcm", "\tx", "\ry", false),
                row("d.dcm", "a=b", "", false),
            ],
        };
        assert_eq!(
            log.to_csv(),
            "File,Tag,Old value,New value,Source,Action,Override,Tool\n\
             '=a.dcm,\"(0008,0080) Institution Name\",'=1+1,'+cmd,You,edit,no,\n\
             b.dcm,\"(0008,0080) Institution Name\",'-2.5,'@SUM(A1),You,edit,no,\n\
             c.dcm,\"(0008,0080) Institution Name\",'\tx,\"'\ry\",You,edit,no,\n\
             d.dcm,\"(0008,0080) Institution Name\",a=b,,You,edit,no,\n"
        );
        let json = log.to_json();
        assert!(json.contains("\"old\": \"=1+1\""), "{json}");
        assert!(json.contains("\"new\": \"@SUM(A1)\""), "{json}");
    }

    // A copy skipped writes nothing, so its changes are not in the log.
    #[test]
    fn a_skipped_copy_has_no_rows_and_a_copy_names_the_copy() {
        let (disk, mut workspace) = opened();
        let a = id(&workspace, &["ct", "ct-001.dcm"]);
        let b = id(&workspace, &["ct", "ct-002.dcm"]);
        apply(
            &mut workspace,
            CommandKind::BulkEdit,
            vec![
                Edit::set_value(a, ElementPath::top(INSTITUTION_NAME), "X"),
                Edit::set_value(b, ElementPath::top(INSTITUTION_NAME), "X"),
            ],
            Source::User,
        );
        let out = Path::new("/out");
        disk.put(&out.join("ct").join("ct-002.dcm"), b"there".to_vec());
        let options = SaveOptions {
            mode: SaveMode::Copies,
            output_folder: Some(out.to_path_buf()),
            layout: Layout::MirrorSource,
            clash: ClashPolicy::Skip,
            ..date()
        };
        let plan = plan(&workspace, &options, &disk);
        assert_eq!(plan.skipped().count(), 1);
        assert_eq!(plan.change_log.len(), 1);
        assert_eq!(
            plan.change_log[0].file,
            display_path(&out.join("ct").join("ct-001.dcm"))
        );
        assert_eq!(plan.change_log[0].action, "bulk edit");
    }

    #[test]
    fn the_log_goes_to_the_data_file_and_the_export_beside_the_save() {
        let (disk, mut workspace) = opened();
        let ct = id(&workspace, &["ct", "ct-001.dcm"]);
        apply(
            &mut workspace,
            CommandKind::SetValue,
            vec![Edit::set_value(ct, ElementPath::top(INSTITUTION_NAME), "X")],
            Source::User,
        );
        let plan = plan(&workspace, &date(), &disk);
        let (csv, json) = plan.change_log_export.clone().unwrap();
        let log = ChangeLog::new(&plan, "2026-12-07 14:02:00");
        let data = Path::new("/data").join("changelog-20261207-140200.json");
        write_change_log(&plan, &log, Some(&data), &disk).unwrap();
        let read = |path: &Path| String::from_utf8(disk.get(path).unwrap()).unwrap();
        // The JSON holds every column; the name the dry run groups by is
        // not one.
        let mut columns = log.clone();
        columns.rows.iter_mut().for_each(|row| row.name.clear());
        assert_eq!(ChangeLog::from_json(&read(&data)), Ok(columns));
        assert_eq!(read(&json), read(&data));
        assert_eq!(read(&csv), log.to_csv());

        // Written again, the export is never overwritten.
        let error = write_change_log(&plan, &log, None, &disk).unwrap_err();
        assert!(error.contains("changelog.csv"), "{error}");
    }

    #[test]
    fn a_failure_is_reported_with_the_file() {
        let (disk, workspace) = opened();
        let plan = plan(&workspace, &date(), &disk);
        let log = ChangeLog::new(&plan, "now");
        let data = Path::new("/data").join("changelog.json");
        disk.fail(Op::WriteJournal, 0);
        let error = write_change_log(&plan, &log, Some(&data), &disk).unwrap_err();
        assert!(error.contains("changelog.json"), "{error}");
        assert!(error.contains("injected failure"), "{error}");
    }
}
