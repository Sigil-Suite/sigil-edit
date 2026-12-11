// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The job history (12.9), in the desktop app only: one record per
//! headless run, with its report, listed in Window › Job History.
//!
//! Every run of SigilEdit's core headless, for an agent, leaves a folder
//! of its own in the app's data folder, beside the recovery file and as
//! private as it: `jobs/<id>/`, named for when the run started, in UTC
//! (`20261210-140500`), with ` (2)` and so on when that is taken. It holds
//! two files:
//!
//! - `report.txt`, the run's report ([`RunReport::text`]): its dry run,
//!   then its change log, each row marked as from the agent and naming the
//!   tool that made it (12.8), and each edit or write refused or failed.
//! - `job.json`, the record the history lists ([`JobRecord`]), written
//!   after the report, so a run is listed only once its report is there.
//!
//! Nothing is ever removed: the user deletes a job's folder to remove it.
//! A `job.json` that cannot be read is left out of the list, and the others
//! are still listed ([`JobStore::list`]).

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use sigiledit_model::text::group_thousands;
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::workspace::display_path;
use sigiledit_save::{ChangeLog, DryRun};

use crate::recovery::{RecoveryStore, create_private_dir, create_private_file};

/// The folder of the job history, in the app's data folder.
pub const FOLDER: &str = "jobs";
/// A job's record, in its folder.
pub const RECORD: &str = "job.json";
/// A job's report, in its folder.
pub const REPORT: &str = "report.txt";
/// The Result of a run that ended without a failure.
pub const COMPLETED: &str = "Completed";
/// What the history shows while it lists no job.
pub const NO_JOBS: &str = "No jobs yet";
/// The What of a run that only read: nothing was changed or written.
pub const READ_ONLY: &str = "Read only, nothing written";

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobResult {
    /// It ended without a failure.
    Completed,
    /// It failed: why, as the history shows it, such as *Failed at file
    /// 412, nothing written*.
    Failed(String),
}

impl JobResult {
    /// The Result column's text.
    pub fn text(&self) -> &str {
        match self {
            Self::Completed => COMPLETED,
            Self::Failed(reason) => reason,
        }
    }
}

/// One run, as the history lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRecord {
    /// The name of the job's folder: always the folder it was read from,
    /// never what the file says.
    #[serde(skip)]
    pub id: String,
    /// When the run started, in local time with its offset (RFC 3339).
    pub started: String,
    /// Who ran it: the agent client's name, as it gave it.
    pub client: String,
    /// What it did, such as *De-identify, Write copies*.
    pub what: String,
    /// How many files it wrote.
    pub files: usize,
    /// How it ended.
    pub result: JobResult,
}

impl JobRecord {
    /// When the run started; `None` when the record does not say.
    pub fn started_at(&self) -> Option<DateTime<FixedOffset>> {
        DateTime::parse_from_rfc3339(&self.started).ok()
    }
}

/// When a run started, as the history's When column shows it, in the
/// offset of `now`: *Today 14:05*, *Yesterday 17:12*, or else the date,
/// *2026-12-07 09:03*.
pub fn when_text(started: DateTime<FixedOffset>, now: DateTime<FixedOffset>) -> String {
    let started = started.with_timezone(&now.timezone());
    let (day, today) = (started.date_naive(), now.date_naive());
    let time = started.format("%H:%M");
    if day == today {
        format!("Today {time}")
    } else if today.pred_opt() == Some(day) {
        format!("Yesterday {time}")
    } else {
        format!("{} {time}", started.format("%Y-%m-%d"))
    }
}

/// The history's Files column: *1,251*.
pub fn files_text(files: usize) -> String {
    group_thousands(files)
}

/// Where the job history is kept: see the module documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobStore {
    dir: PathBuf,
}

impl JobStore {
    /// The history in the folder `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The history in the app's data folder `data_dir`: its [`FOLDER`].
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::new(data_dir.join(FOLDER))
    }

    /// The history beside the recovery file; `None` when this machine has
    /// no data folder.
    pub fn default_location() -> Option<Self> {
        RecoveryStore::default_location().map(|store| Self::in_data_dir(&store.data_dir()))
    }

    /// The history's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Records the run `report`: a new folder holding its report, then its
    /// record. The record, as listed.
    pub fn record(&self, report: &RunReport) -> io::Result<JobRecord> {
        create_private_dir(&self.dir)?;
        let taken: Vec<String> = std::fs::read_dir(&self.dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let id = sigiledit_save::unique_name(taken.iter().map(String::as_str), &report.stamp);
        let folder = self.dir.join(&id);
        create_private_dir(&folder)?;
        let mut file = create_private_file(&folder.join(REPORT))?;
        file.write_all(report.text().as_bytes())?;
        file.sync_all()?;
        drop(file);
        let record = JobRecord {
            id,
            started: report.started.clone(),
            client: report.client.clone(),
            what: report.what(),
            files: report.files(),
            result: report.result(),
        };
        let json = serde_json::to_string_pretty(&record).map_err(io::Error::other)?;
        let mut file = create_private_file(&folder.join(RECORD))?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
        Ok(record)
    }

    /// Every run recorded, the newest first. A folder whose record is
    /// missing or cannot be read is left out.
    pub fn list(&self) -> Vec<JobRecord> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut records: Vec<(DateTime<FixedOffset>, JobRecord)> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let json = std::fs::read_to_string(entry.path().join(RECORD)).ok()?;
                let mut record: JobRecord = serde_json::from_str(&json).ok()?;
                record.id = entry.file_name().to_string_lossy().into_owned();
                Some((record.started_at()?, record))
            })
            .collect();
        records.sort_by(|(a, first), (b, second)| b.cmp(a).then(second.id.cmp(&first.id)));
        records.into_iter().map(|(_, record)| record).collect()
    }

    /// The report of `record`.
    pub fn report_path(&self, record: &JobRecord) -> PathBuf {
        self.dir.join(&record.id).join(REPORT)
    }
}

/// What a run did, by kind, as the What column names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The tag tools.
    TagEdits,
    /// The RT semantic tools (5.5).
    RtEdits,
    /// `regenerate_uids`.
    RegenerateUids,
    /// `deidentify`.
    Deidentify,
    /// `request_save`, which writes copies headless.
    WriteCopies,
}

impl Action {
    /// The action of a tool that succeeded, named `tool`; `None` for one
    /// that only reads.
    pub fn of_tool(tool: &str) -> Option<Self> {
        match tool {
            "set_element"
            | "add_element"
            | "delete_element"
            | "add_sequence_item"
            | "remove_sequence_item"
            | "bulk_edit" => Some(Self::TagEdits),
            "set_beam_angle" | "shift_isocenter" | "scale_mu" | "rename_structure"
            | "recolor_structure" => Some(Self::RtEdits),
            "regenerate_uids" => Some(Self::RegenerateUids),
            "deidentify" => Some(Self::Deidentify),
            "request_save" => Some(Self::WriteCopies),
            _ => None,
        }
    }

    /// Its words in the What column.
    pub fn text(self) -> &'static str {
        match self {
            Self::TagEdits => "Tag edits",
            Self::RtEdits => "RT edits",
            Self::RegenerateUids => "Regenerate UIDs",
            Self::Deidentify => "De-identify",
            Self::WriteCopies => "Write copies",
        }
    }
}

/// One write of copies of the pending edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiesWritten {
    /// How many copies were written; `None` until the write has ended.
    pub files: Option<usize>,
    /// Its change log.
    pub log: Option<ChangeLog>,
}

/// One de-identification run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeidRun {
    /// How many files it was to de-identify: its dry run.
    pub files: usize,
    /// The folder its copies go into.
    pub output: PathBuf,
    /// How many copies it wrote; `None` until it has ended.
    pub written: Option<usize>,
    /// Its change report, as CSV: its change log.
    pub change_report: String,
    /// The files it did not write, with why.
    pub not_written: Vec<(String, String)>,
}

/// What one headless run did, gathered as it runs, for its report and its
/// record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunReport {
    /// When it started, in local time with its offset (RFC 3339).
    pub started: String,
    /// When it started, in UTC, as its folder is named.
    pub stamp: String,
    /// The agent clients that ran it, by the names they gave.
    pub client: String,
    /// What it did, each kind once, in the order first done.
    pub actions: Vec<Action>,
    /// Each dry run worked out, by `dry_run` or before a write of copies.
    pub dry_runs: Vec<DryRun>,
    /// Each write of copies.
    pub copies: Vec<CopiesWritten>,
    /// Each de-identification.
    pub deids: Vec<DeidRun>,
    /// Each call of a tool that edits or writes that was refused, by the
    /// headless rules or the tool's own checks, or failed: the tool and
    /// why.
    pub refused: Vec<String>,
    /// Why it failed, when a write failed.
    pub failure: Option<String>,
    /// Whether a dry run was worked out since the last write of copies
    /// began.
    dry_run_since_write: bool,
}

impl RunReport {
    /// A run starting now.
    pub fn starting_now() -> Self {
        let now = chrono::Local::now();
        Self {
            started: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            stamp: now
                .with_timezone(&chrono::Utc)
                .format("%Y%m%d-%H%M%S")
                .to_string(),
            ..Self::default()
        }
    }

    /// Adds the agent client `client`, unless it is named already.
    pub fn add_client(&mut self, client: &str) {
        if self.client.split(", ").any(|known| known == client) {
            return;
        }
        if !self.client.is_empty() {
            self.client.push_str(", ");
        }
        self.client.push_str(client);
    }

    /// The tool `tool` succeeded.
    pub fn done(&mut self, tool: &str) {
        if let Some(action) = Action::of_tool(tool)
            && !self.actions.contains(&action)
        {
            self.actions.push(action);
        }
    }

    /// Adds a dry run worked out now.
    pub fn add_dry_run(&mut self, dry_run: DryRun) {
        self.dry_runs.push(dry_run);
        self.dry_run_since_write = true;
    }

    /// Adds a write of copies, begun now.
    pub fn add_copies(&mut self, copies: CopiesWritten) {
        self.copies.push(copies);
        self.dry_run_since_write = false;
    }

    /// Whether a dry run was worked out since the last write of copies
    /// began.
    pub fn has_dry_run_since_write(&self) -> bool {
        self.dry_run_since_write
    }

    /// The What column: each kind of thing done, or [`READ_ONLY`].
    pub fn what(&self) -> String {
        if self.actions.is_empty() {
            return READ_ONLY.to_owned();
        }
        self.actions
            .iter()
            .map(|action| action.text())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// How many files it wrote: copies and de-identified copies.
    pub fn files(&self) -> usize {
        let copies: usize = self.copies.iter().filter_map(|copies| copies.files).sum();
        let deids: usize = self.deids.iter().filter_map(|run| run.written).sum();
        copies + deids
    }

    /// How it ended.
    pub fn result(&self) -> JobResult {
        match &self.failure {
            Some(reason) => JobResult::Failed(reason.clone()),
            None => JobResult::Completed,
        }
    }

    /// The report: see the module documentation.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "SigilEdit headless run");
        let _ = writeln!(out, "Started: {}", self.started);
        let _ = writeln!(out, "Agent: {}", self.client);
        let _ = writeln!(out, "What: {}", self.what());
        let _ = writeln!(out, "Files written: {}", files_text(self.files()));
        let _ = writeln!(out, "Result: {}", self.result().text());
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Every change below was made by the agent, without review: a headless run writes \
             copies only, into the output folder, and never saves in place (12.9)."
        );

        let _ = writeln!(out);
        let _ = writeln!(out, "== Dry run ==");
        if self.dry_runs.is_empty() && self.deids.is_empty() {
            let _ = writeln!(out, "None: the run asked for none and wrote nothing.");
        }
        for (index, dry_run) in self.dry_runs.iter().enumerate() {
            let _ = writeln!(out);
            write_dry_run(&mut out, index + 1, dry_run);
        }
        for run in &self.deids {
            let _ = writeln!(out);
            let _ = writeln!(
                out,
                "De-identify {} into {}",
                count_text(run.files, "file", "files"),
                display_path(&run.output)
            );
        }

        let _ = writeln!(out);
        let _ = writeln!(out, "== Change log ==");
        if self.copies.is_empty() && self.deids.is_empty() {
            let _ = writeln!(out, "None: nothing was written.");
        }
        for copies in &self.copies {
            let _ = writeln!(out);
            match copies.files {
                Some(files) => {
                    let _ = writeln!(out, "Copies written: {}", files_text(files));
                }
                None => {
                    let _ = writeln!(out, "Copies not written");
                }
            }
            match &copies.log {
                Some(log) => {
                    let _ = writeln!(out, "Saved: {} ({})", log.saved, log.mode);
                    out.push_str(&log.to_csv());
                }
                None => {
                    let _ = writeln!(out, "No change log.");
                }
            }
        }
        for run in &self.deids {
            let _ = writeln!(out);
            match run.written {
                Some(written) => {
                    let _ = writeln!(
                        out,
                        "De-identified copies written: {} into {}",
                        files_text(written),
                        display_path(&run.output)
                    );
                }
                None => {
                    let _ = writeln!(out, "De-identification did not finish.");
                }
            }
            out.push_str(&run.change_report);
            if !run.change_report.is_empty() && !run.change_report.ends_with('\n') {
                out.push('\n');
            }
            for (file, reason) in &run.not_written {
                let _ = writeln!(out, "Not written: {file}: {reason}");
            }
        }

        if !self.refused.is_empty() {
            let _ = writeln!(out);
            let _ = writeln!(out, "== Refused or failed ==");
            for reason in &self.refused {
                let _ = writeln!(out, "{reason}");
            }
        }
        out
    }
}

/// Writes the `number`th dry run, `dry_run`, as the Save changes dialog's
/// *Dry run* column shows it.
fn write_dry_run(out: &mut String, number: usize, dry_run: &DryRun) {
    let _ = writeln!(out, "Dry run {number}: {}", dry_run.status);
    let _ = writeln!(
        out,
        "Files written: {} · Tags changed: {} · Stale dose: {}",
        files_text(dry_run.files_written),
        group_thousands(dry_run.tags_changed),
        dry_run.stale_dose
    );
    for row in &dry_run.rows {
        let _ = writeln!(out, "  {}: {}", row.file, row.change);
    }
    for note in dry_run
        .stale_notes
        .iter()
        .chain(&dry_run.uid_notes)
        .chain(&dry_run.agent_note)
    {
        let _ = writeln!(out, "  {note}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_save::{ChangeLogRow, DryRunRow};

    /// A folder of its own for one test, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("sigiledit-jobs-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn at(text: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(text).unwrap()
    }

    fn run(started: &str, stamp: &str) -> RunReport {
        RunReport {
            started: started.to_owned(),
            stamp: stamp.to_owned(),
            client: "Test Agent".to_owned(),
            ..RunReport::default()
        }
    }

    fn agent_row() -> ChangeLogRow {
        ChangeLogRow {
            file: "ct-001.dcm".to_owned(),
            tag: "(0008,0080) Institution Name".to_owned(),
            old: "HOSPITAL".to_owned(),
            new: "AGENT HOSPITAL".to_owned(),
            source: "Agent".to_owned(),
            action: "edit".to_owned(),
            overridden: false,
            tool: "set_element".to_owned(),
            name: "Institution Name".to_owned(),
        }
    }

    fn dry_run() -> DryRun {
        DryRun {
            status: "Up to date",
            files_written: 1,
            tags_changed: 1,
            stale_dose: 0,
            rows: vec![DryRunRow {
                file: "ct-001.dcm".to_owned(),
                change: "Institution Name".to_owned(),
            }],
            stale_notes: Vec::new(),
            agent_note: Some("1 edit came from an agent.".to_owned()),
            uid_notes: Vec::new(),
        }
    }

    // @req-12.9 @unit: When reads Today, Yesterday or the date, in the
    // offset of now.
    #[test]
    fn when_reads_today_yesterday_or_the_date() {
        let now = at("2026-12-10T18:30:00+01:00");
        assert_eq!(
            when_text(at("2026-12-10T14:05:00+01:00"), now),
            "Today 14:05"
        );
        assert_eq!(
            when_text(at("2026-12-09T17:12:00+01:00"), now),
            "Yesterday 17:12"
        );
        assert_eq!(
            when_text(at("2026-12-07T09:03:00+01:00"), now),
            "2026-12-07 09:03"
        );
        // Started in another offset: shown in now's.
        assert_eq!(
            when_text(at("2026-12-09T23:30:00+00:00"), now),
            "Today 00:30"
        );
        assert_eq!(files_text(1251), "1,251");
    }

    // @req-12.9 @unit: runs are recorded and listed newest first, each
    // with its report; with none, the list is empty.
    #[test]
    fn runs_are_listed_newest_first() {
        let dir = Dir::new("list");
        let store = JobStore::new(&dir.0);
        assert!(store.list().is_empty(), "no folder: no jobs");
        let older = store
            .record(&run("2026-12-09T17:12:00+01:00", "20261209-161200"))
            .unwrap();
        let mut failed = run("2026-12-10T14:05:00+01:00", "20261210-130500");
        failed.failure = Some("Failed at file 412, nothing written".to_owned());
        let newer = store.record(&failed).unwrap();
        // The same second again: a folder of its own.
        let same = store
            .record(&run("2026-12-10T14:05:00+01:00", "20261210-130500"))
            .unwrap();
        assert_eq!(newer.id, "20261210-130500");
        assert_eq!(same.id, "20261210-130500 (2)");

        let listed = store.list();
        assert_eq!(
            listed
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            [same.id.as_str(), newer.id.as_str(), older.id.as_str()]
        );
        assert_eq!(listed[1], newer);
        assert_eq!(
            listed[1].result.text(),
            "Failed at file 412, nothing written"
        );
        assert_eq!(listed[2].result, JobResult::Completed);
        assert_eq!(listed[2].what, READ_ONLY);
        assert_eq!(listed[2].client, "Test Agent");
        assert_eq!(
            store.report_path(&listed[2]),
            dir.0.join(&older.id).join(REPORT)
        );
        assert!(store.report_path(&listed[2]).is_file());
    }

    // @req-12.9 @unit: a job whose record cannot be read is left out, and
    // the others are still listed; the folder name, not the file, is its
    // id.
    #[test]
    fn a_broken_record_is_skipped() {
        let dir = Dir::new("broken");
        let store = JobStore::new(&dir.0);
        store
            .record(&run("2026-12-09T17:12:00+01:00", "20261209-161200"))
            .unwrap();
        for (name, json) in [
            ("broken", "{ not json"),
            (
                "no-date",
                r#"{"started":"soon","client":"A","what":"B","files":1,"result":"completed"}"#,
            ),
        ] {
            std::fs::create_dir_all(dir.0.join(name)).unwrap();
            std::fs::write(dir.0.join(name).join(RECORD), json).unwrap();
        }
        std::fs::create_dir_all(dir.0.join("empty")).unwrap();
        std::fs::create_dir_all(dir.0.join("moved")).unwrap();
        std::fs::write(
            dir.0.join("moved").join(RECORD),
            r#"{"id":"../elsewhere","started":"2026-12-10T08:00:00+01:00","client":"A","what":"B","files":2,"result":{"failed":"Stopped"}}"#,
        )
        .unwrap();
        let listed = store.list();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, "moved");
        assert_eq!(listed[0].result, JobResult::Failed("Stopped".to_owned()));
        assert_eq!(
            store.report_path(&listed[0]),
            dir.0.join("moved").join(REPORT)
        );
    }

    // @req-12.9 @req-12.8 @unit: the report holds the dry run, then the
    // change log, whose rows mark each edit as the agent's and name its
    // tool; then what was refused. What, Files and Result follow what the
    // run did.
    #[test]
    fn the_report_holds_the_dry_run_and_the_change_log() {
        let mut report = run("2026-12-10T14:05:00+01:00", "20261210-130500");
        report.add_client("Test Agent");
        report.add_client("Other Agent");
        assert_eq!(report.client, "Test Agent, Other Agent");
        for tool in ["get_tags", "set_element", "bulk_edit", "request_save"] {
            report.done(tool);
        }
        assert!(!report.has_dry_run_since_write());
        report.add_dry_run(dry_run());
        report.add_dry_run(dry_run());
        assert!(report.has_dry_run_since_write());
        report.add_copies(CopiesWritten {
            files: Some(1),
            log: Some(ChangeLog {
                version: sigiledit_save::CHANGE_LOG_VERSION,
                saved: "2026-12-10T14:06:00+01:00".to_owned(),
                mode: "copies".to_owned(),
                rows: vec![agent_row()],
            }),
        });
        assert!(
            !report.has_dry_run_since_write(),
            "the next write needs a dry run of its own"
        );
        report
            .refused
            .push("request_save: SigilEdit runs headless.".to_owned());
        assert_eq!(report.what(), "Tag edits, Write copies");
        assert_eq!(report.files(), 1);
        assert_eq!(report.result(), JobResult::Completed);

        let text = report.text();
        let dry = text.find("== Dry run ==").unwrap();
        let log = text.find("== Change log ==").unwrap();
        let refused = text.find("== Refused or failed ==").unwrap();
        assert!(dry < log && log < refused, "{text}");
        assert!(text.contains("Dry run 1: Up to date"), "{text}");
        assert!(text.contains("  ct-001.dcm: Institution Name"), "{text}");
        assert!(text.contains("1 edit came from an agent."), "{text}");
        assert!(text.contains("Copies written: 1"), "{text}");
        assert!(
            text.contains("File,Tag,Old value,New value,Source,Action,Override,Tool"),
            "{text}"
        );
        assert!(
            text.contains(
                "ct-001.dcm,\"(0008,0080) Institution Name\",HOSPITAL,AGENT HOSPITAL,Agent,edit,no,set_element"
            ),
            "{text}"
        );
        assert!(text.contains("request_save: SigilEdit runs headless."));
        assert!(text.contains("Agent: Test Agent, Other Agent"));
        assert!(text.contains("Result: Completed"));
    }

    // @req-12.9 @unit: a de-identification's dry run is the files it is
    // to write; its change log is its change report; a failure is the
    // Result.
    #[test]
    fn a_deidentification_is_reported() {
        let mut report = run("2026-12-10T14:05:00+01:00", "20261210-130500");
        assert_eq!(report.what(), READ_ONLY);
        let empty = report.text();
        assert!(empty.contains("None: the run asked for none and wrote nothing."));
        assert!(empty.contains("None: nothing was written."));
        report.done("deidentify");
        let output = std::env::temp_dir().join("out").join("deidentified-x");
        report.deids.push(DeidRun {
            files: 3,
            output: output.clone(),
            written: Some(2),
            change_report: "File,Tag,Action\nct-001.dcm,(0010,0010),replaced".to_owned(),
            not_written: vec![("ct-003.dcm".to_owned(), "changed on disk".to_owned())],
        });
        report.failure = Some("Failed at file 3, nothing written".to_owned());
        assert_eq!(report.what(), "De-identify");
        assert_eq!(report.files(), 2);
        let text = report.text();
        assert!(text.contains(&format!(
            "De-identify 3 files into {}",
            display_path(&output)
        )));
        assert!(text.contains("ct-001.dcm,(0010,0010),replaced\n"));
        assert!(text.contains("Not written: ct-003.dcm: changed on disk"));
        assert!(text.contains("Result: Failed at file 3, nothing written"));
        assert_eq!(
            report.result(),
            JobResult::Failed("Failed at file 3, nothing written".to_owned())
        );
    }
}
