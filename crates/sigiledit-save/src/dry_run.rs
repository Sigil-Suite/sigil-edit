// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The dry run (requirement 9.4): the *Dry run* column of the *Save
//! changes* dialog, read from the [`SavePlan`] the save writes, so it
//! previews exactly what is written, and writes nothing itself.
//!
//! - **Counts.** *files written*, *tags changed* (the change log's rows) and
//!   *stale dose* (the RTDOSEs flagged as no longer matching an edited
//!   plan, 5.7).
//! - **Rows.** One per file written, in the plan's order, with its name and
//!   what changes in it: the names of the elements changed, in the order
//!   first changed, as *Gantry Angle ×178* when one changes more than once,
//!   the first two and *+N more* when more than two change. An unedited
//!   copy reads *unchanged copy*. Three or more files in a row in the same
//!   folder, of the same kind and with the same changes collapse into the
//!   first and *… N more ‹kind› files*. With new SOP Instance UIDs chosen
//!   (6.2), each UID the choice changes follows, a row each and never
//!   collapsed: *SOP Instance UID → 2.25.…*, *Media Storage SOP Instance
//!   UID → 2.25.…* and each reference updated. A DICOMDIR rebuilt (6.5)
//!   reads *rebuilt*, after the files. The change log is the last row.
//! - **Notes.** One per stale dose, in the warn colours; then one when the
//!   save includes agent edits; then, with new SOP Instance UIDs chosen
//!   (6.2), the notes on references not updated. The new UIDs, their Media
//!   Storage SOP Instance UID (0002,0003) lines and the references updated
//!   are rows of the change log like any change, so the counts and rows
//!   include them.

use sigiledit_model::tree::labels::count_text;

use crate::plan::{Action, PlanEntry, SavePlan};

/// The dry run's status: it is worked out again whenever an option changes,
/// before the dialog shows it.
pub const UP_TO_DATE: &str = "Up to date";
/// What changes in a copy of a file with no pending edits.
pub const UNCHANGED_COPY: &str = "unchanged copy";
/// What changes in a DICOMDIR rebuilt (6.5): it is written again.
pub const DICOMDIR_REBUILT: &str = "rebuilt";
/// The change log's row when it is not exported: it is still written.
pub const CHANGE_LOG_ROW: &str = "change log";

/// The note on one stale dose (5.7), named `name`: *RTDOSE “Plan dose” no
/// longer matches the edited plan. It is not recalculated.* The dry run and
/// the pending-changes view both say it.
pub fn stale_note(name: &str) -> String {
    format!("RTDOSE “{name}” no longer matches the edited plan. It is not recalculated.")
}

/// How many files in a row, alike, collapse into one.
const COLLAPSE_AT: usize = 3;

/// One row of the dry run's file list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DryRunRow {
    /// The file's name, *… N more CT files*, or the change log's.
    pub file: String,
    /// What changes in it, or the change log's number of rows.
    pub change: String,
}

/// The *Dry run* column: see the module documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DryRun {
    /// [`UP_TO_DATE`].
    pub status: &'static str,
    /// The *files written* tile.
    pub files_written: usize,
    /// The *tags changed* tile.
    pub tags_changed: usize,
    /// The *stale dose* tile.
    pub stale_dose: usize,
    /// The file list, the change log last.
    pub rows: Vec<DryRunRow>,
    /// One warning per stale dose.
    pub stale_notes: Vec<String>,
    /// The note on agent edits, when the save includes any.
    pub agent_note: Option<String>,
    /// The notes on the *UIDs* choice (6.2, 6.5): with new SOP Instance
    /// UIDs, that references in files not loaded are not updated, and the
    /// references to a shared UID left unchanged. Empty with *Keep existing
    /// UIDs*.
    pub uid_notes: Vec<String>,
}

/// One file's row before runs are collapsed, with what makes two files
/// alike.
struct FileRow<'a> {
    entry: &'a PlanEntry,
    name: String,
    change: String,
}

impl FileRow<'_> {
    fn alike(&self, other: &FileRow) -> bool {
        self.entry.folder == other.entry.folder
            && self.entry.kind == other.entry.kind
            && self.change == other.change
    }
}

/// The last part of a path, as text.
fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl SavePlan {
    /// The dry run of this plan: see the [module documentation](crate::dry_run).
    pub fn dry_run(&self) -> DryRun {
        let files: Vec<FileRow> = self
            .entries
            .iter()
            .filter(|entry| entry.action != Action::Skip)
            .map(|entry| FileRow {
                entry,
                name: file_name(&entry.target),
                change: self.changes_in(entry),
            })
            .collect();

        let mut rows = Vec::new();
        let mut at = 0;
        while at < files.len() {
            let first = &files[at];
            let run = files[at..]
                .iter()
                .take_while(|row| row.alike(first))
                .count();
            rows.push(DryRunRow {
                file: first.name.clone(),
                change: first.change.clone(),
            });
            if run >= COLLAPSE_AT {
                rows.push(DryRunRow {
                    file: format!("… {} more {} files", run - 1, first.entry.kind),
                    change: first.change.clone(),
                });
                at += run;
            } else {
                at += 1;
            }
        }
        // The *New SOP Instance UIDs* choice (6.2): each new UID, its Media
        // Storage SOP Instance UID and each reference updated, a row each.
        rows.extend(self.uid_changes.iter().map(|row| DryRunRow {
            file: file_name(std::path::Path::new(&row.file)),
            change: format!("{} → {}", row.name, row.new),
        }));
        rows.extend(self.generated.iter().map(|generated| DryRunRow {
            file: file_name(&generated.target),
            change: DICOMDIR_REBUILT.to_owned(),
        }));
        rows.push(DryRunRow {
            file: self.change_log_name(),
            change: count_text(self.change_log.len(), "row", "rows"),
        });

        DryRun {
            status: UP_TO_DATE,
            files_written: self.file_count(),
            tags_changed: self.change_log.len(),
            stale_dose: self.options.stale_doses.len(),
            rows,
            stale_notes: self
                .options
                .stale_doses
                .iter()
                .map(|dose| stale_note(&dose.name))
                .collect(),
            agent_note: (self.agent_edits > 0).then(|| {
                format!(
                    "Includes {}, shown in pending changes.",
                    count_text(self.agent_edits, "agent edit", "agent edits")
                )
            }),
            uid_notes: self.uid_notes.clone(),
        }
    }

    /// What changes in `entry`: see the module documentation.
    fn changes_in(&self, entry: &PlanEntry) -> String {
        if !entry.edited {
            return UNCHANGED_COPY.to_owned();
        }
        let file = sigiledit_model::workspace::display_path(&entry.target);
        let mut names: Vec<(&str, usize)> = Vec::new();
        for row in self.change_log.iter().filter(|row| row.file == file) {
            match names.iter_mut().find(|(name, _)| *name == row.name) {
                Some((_, count)) => *count += 1,
                None => names.push((&row.name, 1)),
            }
        }
        let shown: Vec<String> = names
            .iter()
            .take(2)
            .map(|(name, count)| match count {
                1 => (*name).to_owned(),
                _ => format!("{name} ×{count}"),
            })
            .collect();
        let mut text = shown.join(", ");
        if names.len() > 2 {
            text.push_str(&format!(" +{} more", names.len() - 2));
        }
        text
    }

    /// The change log's row: its exported files, or [`CHANGE_LOG_ROW`].
    fn change_log_name(&self) -> String {
        match (&self.change_log_export, self.options.export_change_log) {
            (Some((csv, json)), _) => {
                let csv = file_name(csv);
                let json = file_name(json);
                let stem = csv.strip_suffix(".csv").unwrap_or(&csv);
                match json.strip_prefix(stem) {
                    Some(extension) => format!("{csv} / {extension}"),
                    None => format!("{csv} / {json}"),
                }
            }
            (None, true) => "changelog.csv / .json".to_owned(),
            (None, false) => CHANGE_LOG_ROW.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{SaveMode, SaveOptions, StaleDose, plan};
    use crate::test_disk::{opened, set};
    use sigiledit_dicom::ElementPath;
    use sigiledit_model::{CommandKind, Edit, FileId, Source, Workspace};
    use std::path::Path;

    const STUDY_ID: u32 = 0x0020_0010;
    const SERIES_DESCRIPTION: u32 = 0x0008_103E;

    fn date() -> SaveOptions {
        SaveOptions::new("2026-12-07")
    }

    fn rows(dry: &DryRun) -> Vec<(&str, &str)> {
        dry.rows
            .iter()
            .map(|row| (row.file.as_str(), row.change.as_str()))
            .collect()
    }

    fn id(workspace: &Workspace, name: &str) -> FileId {
        let path = Path::new("/p").join("ct").join(name);
        workspace
            .files()
            .iter()
            .find(|open| open.location == sigiledit_model::Location::Disk(path.clone()))
            .expect("the CT is open")
            .id
    }

    // @req-9.4: the counts, and one row per file with what changes in it.
    #[test]
    fn the_counts_and_each_files_changes() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm", "rt/rtplan-01.dcm"]);
        let ct = id(&workspace, "ct-001.dcm");
        for value in ["A", "B"] {
            workspace
                .apply(
                    CommandKind::SetValue,
                    vec![Edit::set_value(ct, ElementPath::top(STUDY_ID), value)],
                    Source::User,
                )
                .unwrap();
        }
        let dry = plan(&workspace, &date(), &disk).dry_run();
        assert_eq!(dry.status, UP_TO_DATE);
        assert_eq!(dry.files_written, 2);
        assert_eq!(dry.tags_changed, 4);
        assert_eq!(dry.stale_dose, 0);
        assert_eq!(
            rows(&dry),
            [
                ("ct-001.dcm", "Institution Name, Study ID ×2"),
                ("rtplan-01.dcm", "Institution Name"),
                ("changelog.csv / .json", "4 rows"),
            ]
        );
        assert!(dry.stale_notes.is_empty());
        assert_eq!(dry.agent_note, None);
    }

    /// The SOP Instance UID of `file` in `workspace`.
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
            sigiledit_dicom::Value::Bytes(bytes) => String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned(),
            other => panic!("not a value: {other:?}"),
        }
    }

    // @req-6.2 @req-6.5 @unit: with new SOP Instance UIDs, the dry run
    // lists each new UID, its Media Storage SOP Instance UID and each
    // reference updated on a line of its own, counts the files and tags
    // they add, and carries the notes; it changes when the choice does.
    #[test]
    fn new_uids_are_listed_line_by_line() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let ct = id(&workspace, "ct-001.dcm");
        let keep = plan(&workspace, &date(), &disk).dry_run();
        assert_eq!(
            rows(&keep),
            [
                ("ct-001.dcm", "Institution Name"),
                ("changelog.csv / .json", "1 row"),
            ]
        );
        assert!(keep.uid_notes.is_empty());

        let options = SaveOptions {
            uids: crate::uids::UidChoice::NewSop,
            uid_seed: 12,
            ..date()
        };
        let new = sop_uid(&crate::uids::prepare(&workspace, &options), ct);
        let plan = plan(&workspace, &options, &disk);
        let dry = plan.dry_run();
        assert_ne!(dry, keep);
        // The CT and the structure set that references it.
        assert_eq!(dry.files_written, 2);
        assert_eq!(dry.tags_changed, plan.change_log.len());
        let lines = rows(&dry);
        assert!(lines.contains(&("ct-001.dcm", &*format!("SOP Instance UID → {new}"))));
        assert!(lines.contains(&(
            "ct-001.dcm",
            &*format!("Media Storage SOP Instance UID → {new}")
        )));
        let references = plan
            .uid_changes
            .iter()
            .filter(|row| row.name == "Referenced SOP Instance UID")
            .count();
        assert!(references > 0);
        assert_eq!(plan.uid_changes.len(), 2 + references);
        assert_eq!(
            lines
                .iter()
                .filter(|(_, change)| *change == format!("Referenced SOP Instance UID → {new}"))
                .count(),
            references
        );
        assert_eq!(dry.rows.last().unwrap().file, "changelog.csv / .json");
        assert_eq!(
            dry.uid_notes,
            [sigiledit_model::UNLOADED_FILES_NOTE.to_owned()]
        );
    }

    #[test]
    fn more_than_two_names_are_counted() {
        let (disk, mut workspace) = opened();
        let ct = id(&workspace, "ct-001.dcm");
        let edits = [0x0008_0080, STUDY_ID, SERIES_DESCRIPTION, 0x0008_0050]
            .into_iter()
            .map(|tag| Edit::set_value(ct, ElementPath::top(tag), "X"))
            .collect();
        workspace
            .apply(CommandKind::SetValue, edits, Source::User)
            .unwrap();
        let dry = plan(&workspace, &date(), &disk).dry_run();
        assert_eq!(dry.rows[0].change, "Institution Name, Study ID +2 more");
    }

    // Long runs of similar files collapse: three alike do, two do not.
    #[test]
    fn three_files_alike_collapse_and_two_do_not() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm", "ct/ct-002.dcm"]);
        let dry = plan(&workspace, &date(), &disk).dry_run();
        assert_eq!(
            rows(&dry),
            [
                ("ct-001.dcm", "Institution Name"),
                ("ct-002.dcm", "Institution Name"),
                ("changelog.csv / .json", "2 rows"),
            ]
        );

        let (disk, mut workspace) = opened();
        set(
            &mut workspace,
            &[
                "ct/ct-001.dcm",
                "ct/ct-002.dcm",
                "ct/ct-003.dcm",
                "rt/rtplan-01.dcm",
            ],
        );
        let dry = plan(&workspace, &date(), &disk).dry_run();
        assert_eq!(dry.files_written, 4);
        assert_eq!(
            rows(&dry),
            [
                ("ct-001.dcm", "Institution Name"),
                ("… 2 more CT files", "Institution Name"),
                ("rtplan-01.dcm", "Institution Name"),
                ("changelog.csv / .json", "4 rows"),
            ]
        );
    }

    #[test]
    fn the_last_row_names_the_change_log_ticked_or_not() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let off = SaveOptions {
            export_change_log: false,
            ..date()
        };
        let plan_off = plan(&workspace, &off, &disk);
        assert_eq!(plan_off.change_log_export, None);
        assert_eq!(
            plan_off.dry_run().rows.last(),
            Some(&DryRunRow {
                file: CHANGE_LOG_ROW.to_owned(),
                change: "1 row".to_owned(),
            })
        );

        // A name taken in the folder, ignoring case, moves both on.
        let root = Path::new("/p")
            .join("ct")
            .join(".sigiledit-backups")
            .join("2026-12-07");
        disk.put(&root.join("changelog.csv"), b"x".to_vec());
        disk.put(&root.join("CHANGELOG (2).JSON"), b"x".to_vec());
        let plan = plan(&workspace, &date(), &disk);
        assert_eq!(
            plan.change_log_export,
            Some((
                root.join("changelog (3).csv"),
                root.join("changelog (3).json")
            ))
        );
        assert_eq!(
            plan.dry_run().rows.last().unwrap().file,
            "changelog (3).csv / .json"
        );
    }

    // @req-5.7: a stale dose is counted and warned about, never blocks the
    // save, and nothing is written for it.
    #[test]
    fn a_stale_dose_is_counted_and_noted_and_written_to_nowhere() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["rt/rtplan-01.dcm"]);
        let dose = workspace
            .files()
            .iter()
            .find(|open| open.location.file_name().starts_with("rtdose"))
            .map(|open| open.id)
            .unwrap_or(FileId(999));
        let options = SaveOptions {
            stale_doses: vec![StaleDose {
                dose,
                name: "Plan dose".to_owned(),
            }],
            ..date()
        };
        let plan = plan(&workspace, &options, &disk);
        assert!(plan.can_execute());
        assert!(plan.entries.iter().all(|entry| entry.file != dose));
        let dry = plan.dry_run();
        assert_eq!(dry.stale_dose, 1);
        assert_eq!(dry.files_written, 1);
        assert_eq!(
            dry.stale_notes,
            ["RTDOSE “Plan dose” no longer matches the edited plan. It is not recalculated."]
        );
    }

    #[test]
    fn agent_edits_are_noted() {
        let (disk, mut workspace) = opened();
        let ct = id(&workspace, "ct-001.dcm");
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(ct, ElementPath::top(STUDY_ID), "A")],
                Source::Agent,
            )
            .unwrap();
        let dry = plan(&workspace, &date(), &disk).dry_run();
        assert_eq!(
            dry.agent_note.as_deref(),
            Some("Includes 1 agent edit, shown in pending changes.")
        );
    }

    // An unedited copy is listed as one, and a skipped copy not at all.
    #[test]
    fn copies_list_unchanged_copies_and_leave_out_skipped_ones() {
        let (disk, mut workspace) = opened();
        set(&mut workspace, &["ct/ct-001.dcm"]);
        let out = Path::new("/out");
        let options = SaveOptions {
            mode: SaveMode::Copies,
            output_folder: Some(out.to_path_buf()),
            layout: crate::plan::Layout::MirrorSource,
            clash: crate::plan::ClashPolicy::Skip,
            include_unedited: true,
            ..date()
        };
        disk.put(&out.join("ct").join("ct-001.dcm"), b"there".to_vec());
        let plan = plan(&workspace, &options, &disk);
        let dry = plan.dry_run();
        assert_eq!(dry.files_written, plan.file_count());
        assert!(dry.rows.iter().all(|row| row.file != "ct-001.dcm"));
        assert!(dry.rows.iter().any(|row| row.change == UNCHANGED_COPY));
        assert_eq!(dry.tags_changed, 0);
        assert_eq!(
            plan.change_log_export,
            Some((out.join("changelog.csv"), out.join("changelog.json")))
        );
        // No output folder yet: nothing is exported, the row still says
        // what will be.
        let none = SaveOptions {
            output_folder: None,
            ..options
        };
        let plan = crate::plan::plan(&workspace, &none, &disk);
        assert_eq!(plan.change_log_export, None);
        assert_eq!(
            plan.dry_run().rows.last().unwrap().file,
            "changelog.csv / .json"
        );
    }
}
