// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Window › Job History (12.9), in the desktop app only: the headless
//! runs recorded in the job history ([`crate::jobs`]), the newest first.
//!
//! The list is read from disk each time the dialog opens, so a run that
//! ended while SigilEdit was closed, or while this window was open, is
//! listed. With no data folder, as in a second running copy without one,
//! it lists nothing and says *No jobs yet*. A row's *Report* opens the
//! run's `report.txt` with the system's own app for it, as the info card's
//! links open in the browser ([`crate::links::LinkOpener`]).

use std::path::PathBuf;

use chrono::{DateTime, FixedOffset};

use crate::jobs::{JobRecord, JobResult, JobStore, files_text, when_text};
use crate::ui::JobRow;

/// The dialog's row for `record`, its When as seen at `now`.
pub fn row(record: &JobRecord, now: DateTime<FixedOffset>) -> JobRow {
    JobRow {
        when: record
            .started_at()
            .map(|started| when_text(started, now))
            .unwrap_or_default()
            .into(),
        who: record.client.as_str().into(),
        what: record.what.as_str().into(),
        files: files_text(record.files).into(),
        result: record.result.text().into(),
        failed: matches!(record.result, JobResult::Failed(_)),
    }
}

/// The dialog's rows for `records`, in their order.
pub fn rows(records: &[JobRecord], now: DateTime<FixedOffset>) -> Vec<JobRow> {
    records.iter().map(|record| row(record, now)).collect()
}

/// What the dialog lists, as last read.
#[derive(Debug, Default)]
pub struct JobHistoryState {
    store: Option<JobStore>,
    shown: Vec<JobRecord>,
}

impl JobHistoryState {
    /// Lists nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the history in `store` again; with none, lists nothing.
    pub fn load(&mut self, store: Option<JobStore>) {
        self.shown = store.as_ref().map(JobStore::list).unwrap_or_default();
        self.store = store;
    }

    /// The jobs listed, the newest first.
    pub fn records(&self) -> &[JobRecord] {
        &self.shown
    }

    /// The report of the job listed at `index`.
    pub fn report(&self, index: usize) -> Option<PathBuf> {
        let record = self.shown.get(index)?;
        Some(self.store.as_ref()?.report_path(record))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{NO_JOBS, REPORT, RunReport};
    use crate::recovery::RecoveryStore;
    use crate::test_support::{FakeLinks, exists, find, open_session_with_links};
    use crate::ui::ThemeChoice;
    use slint::Model as _;
    use slint::platform::PointerEventButton;
    use std::rc::Rc;

    /// A folder of its own for one test, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "sigiledit-job-history-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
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

    fn record(started: &str, files: usize, result: JobResult) -> JobRecord {
        JobRecord {
            id: started.to_owned(),
            started: started.to_owned(),
            client: "Test Agent".to_owned(),
            what: "De-identify, Write copies".to_owned(),
            files,
            result,
        }
    }

    // @req-12.9 @unit: a row shows When, Who, What, Files and Result, and
    // is coloured as failed only when the run failed.
    #[test]
    fn rows_show_each_column_and_their_result() {
        let now = at("2026-12-10T18:00:00+01:00");
        let records = [
            record("2026-12-10T14:05:00+01:00", 183, JobResult::Completed),
            record(
                "2026-12-09T17:12:00+01:00",
                1251,
                JobResult::Failed("Failed at file 412, nothing written".to_owned()),
            ),
        ];
        let rows = rows(&records, now);
        assert_eq!(rows[0].when, "Today 14:05");
        assert_eq!(rows[0].who, "Test Agent");
        assert_eq!(rows[0].what, "De-identify, Write copies");
        assert_eq!(rows[0].files, "183");
        assert_eq!(rows[0].result, "Completed");
        assert!(!rows[0].failed);
        assert_eq!(rows[1].when, "Yesterday 17:12");
        assert_eq!(rows[1].files, "1,251");
        assert_eq!(rows[1].result, "Failed at file 412, nothing written");
        assert!(rows[1].failed);
    }

    /// Records two runs in the data folder `dir`: an older completed one
    /// and a newer failed one.
    fn two_runs(dir: &std::path::Path) -> JobStore {
        let store = JobStore::in_data_dir(dir);
        let mut older = RunReport::starting_now();
        older.started = "2026-12-09T17:12:00+01:00".to_owned();
        older.stamp = "20261209-161200".to_owned();
        older.client = "Test Agent".to_owned();
        store.record(&older).unwrap();
        let mut newer = older.clone();
        newer.started = "2026-12-10T14:05:00+01:00".to_owned();
        newer.stamp = "20261210-130500".to_owned();
        newer.failure = Some("Failed at file 412, nothing written".to_owned());
        store.record(&newer).unwrap();
        store
    }

    // @req-12.9 @unit: Window › Job History opens the dialog on the runs
    // in the data folder, read when it opens, the newest first; *Report*
    // opens the run's report; with no run it says No jobs yet. Every part
    // is labelled.
    #[test]
    fn the_dialog_lists_runs_and_opens_their_reports() {
        let dir = Dir::new("dialog");
        let links = Rc::new(FakeLinks::default());
        let session = open_session_with_links(Rc::default(), links.clone());
        let window = session.window();
        session.keep_change_logs(dir.0.clone());

        window.invoke_job_history_requested();
        assert!(window.get_job_history_open());
        assert_eq!(window.get_job_rows().row_count(), 0);
        assert!(exists(window, NO_JOBS));
        find(window, "Close").mock_single_click(PointerEventButton::Left);
        assert!(!window.get_job_history_open());

        // Runs recorded while it was closed are listed when it opens again.
        let store = two_runs(&dir.0);
        window.invoke_job_history_requested();
        slint::platform::update_timers_and_animations();
        let rows = window.get_job_rows();
        assert_eq!(rows.row_count(), 2);
        assert_eq!(
            rows.row_data(0).unwrap().result,
            "Failed at file 412, nothing written"
        );
        assert!(rows.row_data(0).unwrap().failed);
        assert_eq!(rows.row_data(1).unwrap().result, "Completed");
        assert!(!exists(window, NO_JOBS));
        for label in ["Job history", "Jobs", "Report", "Close"] {
            assert!(exists(window, label), "{label}");
        }
        find(window, "Report").mock_single_click(PointerEventButton::Left);
        let listed = store.list();
        let expected = dir.0.join("jobs").join(&listed[0].id).join(REPORT);
        assert_eq!(
            *links.opened.borrow(),
            [expected.to_string_lossy().into_owned()]
        );
        window.invoke_job_report_clicked(7);
        assert_eq!(links.opened.borrow().len(), 1, "no such row");
    }

    // @req-12.9 @unit: with no data folder, nothing is listed.
    #[test]
    fn with_no_data_folder_nothing_is_listed() {
        let mut state = JobHistoryState::new();
        state.load(None);
        assert!(state.records().is_empty());
        assert_eq!(state.report(0), None);
        let dir = Dir::new("state");
        let store = two_runs(&dir.0);
        state.load(Some(store.clone()));
        assert_eq!(state.records().len(), 2);
        assert_eq!(
            state.report(1),
            Some(store.report_path(&state.records()[1]))
        );
        assert_eq!(
            RecoveryStore::new(dir.0.join("recovery.json")).data_dir(),
            dir.0
        );
    }

    // @req-12.9 @req-1.12 @req-1.13 @unit: the dialog fits the 1024 × 700
    // window in both themes, the newest row first, every column on screen.
    #[test]
    fn the_dialog_fits_the_minimum_window_in_both_themes() {
        let dir = Dir::new("fit");
        let session = open_session_with_links(Rc::default(), Rc::new(FakeLinks::default()));
        let window = session.window();
        session.keep_change_logs(dir.0.clone());
        let store = JobStore::in_data_dir(&dir.0);
        for day in 1..=20 {
            let mut run = RunReport::starting_now();
            run.started = format!("2026-11-{day:02}T09:03:00+01:00");
            run.stamp = format!("202611{day:02}-080300");
            run.client = "A client with a long name, longer than the column".to_owned();
            run.failure = Some(
                "Failed at file 412, nothing written: the disk is full, and more besides"
                    .to_owned(),
            );
            store.record(&run).unwrap();
        }
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            window.invoke_job_history_requested();
            slint::platform::update_timers_and_animations();
            assert_eq!(window.get_job_rows().row_count(), 20);
            let dialog = find(window, "Job history");
            assert!(dialog.size().width <= 920.0, "{theme:?}");
            for label in ["Job history", "Jobs", "Report", "Close"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{theme:?}: {label}");
                assert!(at.x >= 0.0 && at.y >= 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
            }
            let first = find(window, "Jobs");
            assert!(first.size().height >= 32.0, "{theme:?}");
            find(window, "Close").mock_single_click(PointerEventButton::Left);
            assert!(!window.get_job_history_open());
        }
    }
}
