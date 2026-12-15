// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pilot gate's measurements (requirement 1.15, SE-74): what each gate
//! test records, and the report the nightly run publishes.
//!
//! Each gate test in `crates/sigiledit/tests/e2e/pilot_gate.rs` is one
//! measurement. It fills in a [`Measurement`] (its value, its limit, and
//! PASS, FAIL or NOT RUN) and [`record`]s it before it asserts, so a
//! failing measurement is reported too. [`record`] writes `<id>.json` into
//! the folder [`REPORT_ENV`] names, one file a test, so tests running in
//! parallel never write one file; with the variable unset it writes
//! nothing. The `gate-report` binary then reads the folder and writes the
//! report, `pilot-gate.md` and `pilot-gate.json`, beside the files.
//!
//! NOT RUN is a state of its own: neither a pass nor a failure. A timing
//! is valid only in a release build ([`timing_valid`]), so a debug build
//! records its timings as NOT RUN; the frame rates need a GPU, which the
//! pipeline's agents do not have, so they are NOT RUN there and the owner
//! measures them by hand.
//!
//! Only the gate's measurements ([`GATED`]: the four of requirement 1.15,
//! and the DRR's redraw rate, 11.13, which F15 measures the same way) are
//! the gate ([`Measurement::gated`]); the other figures are reported beside
//! them and never fail the run. The report holds no path, so it reads the same
//! on every platform.

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The environment variable naming the folder the measurements are
/// written to.
pub const REPORT_ENV: &str = "SIGILEDIT_GATE_REPORT";

/// The environment variable that, set to `1`, makes the frame-rate test
/// fail instead of reporting NOT RUN when it finds no GPU: for the owner's
/// run by hand on the reference GPU.
pub const REQUIRE_GPU_ENV: &str = "SIGILEDIT_GATE_REQUIRE_GPU";

/// The report's Markdown file.
pub const REPORT_MD: &str = "pilot-gate.md";

/// The report's JSON file.
pub const REPORT_JSON: &str = "pilot-gate.json";

/// The note of a timing taken in a debug build.
pub const DEBUG_NOTE: &str = "debug build: timings not valid";

/// The note of a figure reported beside the gate.
pub const REPORTED_NOTE: &str = "reported, no gate limit";

/// The note of a gate measurement whose test wrote no file.
pub const NOT_RECORDED_NOTE: &str =
    "not recorded: the test failed before measuring, or did not run";

/// One of requirement 1.15's measurements, as its test and the report name
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gated {
    /// Its file's name without `.json`.
    pub id: &'static str,
    /// What it measures.
    pub name: &'static str,
    /// The value's unit.
    pub unit: &'static str,
    /// Its limit, as the report shows it.
    pub limit: &'static str,
}

/// Unedited files round-trip byte-identical.
pub const ROUND_TRIP: Gated = Gated {
    id: "1-round-trip",
    name: "Unedited files round-trip byte-identical",
    unit: "%",
    limit: "100 %",
};

/// A full session's headers load in under 5 s.
pub const SESSION_HEADERS: Gated = Gated {
    id: "2-session-headers",
    name: "A 2,500-image session's headers load, patient tree complete",
    unit: "s",
    limit: "< 5 s",
};

/// How many times the gate loads the 2,500-image session, each in a fresh
/// window. It judges their median: one slow moment of a shared pipeline
/// agent cannot fail the gate alone (the same code has measured 2.15 s to
/// 6.19 s on the hosted macOS agent), and a slowdown in most loads still
/// does.
pub const SESSION_HEADERS_LOADS: usize = 3;

/// The median of `values`: the middle one of an odd count, the mean of the
/// two middle ones of an even count, and `None` for none.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    match sorted.len() {
        0 => None,
        n if n % 2 == 1 => Some(sorted[middle]),
        _ => Some((sorted[middle - 1] + sorted[middle]) / 2.0),
    }
}

/// The note of a figure judged on the median of several timings, in
/// seconds, each given in the order taken: "median of 3 loads: 2.10 s,
/// 6.19 s, 2.30 s".
pub fn median_note(what: &str, seconds: &[f64]) -> String {
    let each: Vec<String> = seconds.iter().map(|s| format!("{s:.2} s")).collect();
    format!("median of {} {what}: {}", seconds.len(), each.join(", "))
}

/// Reformats stay at 30 fps or more.
pub const REFORMAT_FRAME_RATE: Gated = Gated {
    id: "3-reformat-frame-rate",
    name: "Reformats redraw while the crosshair is dragged for 10 s (512 × 512 × 300 CT)",
    unit: "fps",
    limit: "≥ 30 fps",
};

/// A CT series renders with the software adapter.
pub const SOFTWARE_ADAPTER: Gated = Gated {
    id: "4-software-adapter",
    name: "A CT series renders with the software adapter forced",
    unit: "shades",
    limit: "≥ 3 shades in a reformat (the series renders)",
};

/// The beam's-eye view's DRR redraws while the arc plays (11.13, SE-79):
/// measured and reported, with no minimum, as its target is still open.
pub const DRR_FRAME_RATE: Gated = Gated {
    id: "5-drr-frame-rate",
    name: "The beam's-eye view's DRR redraws while the arc is stepped for 10 s",
    unit: "fps",
    limit: "reported, no minimum",
};

/// The gate's measurements: the report has a row for each, FAIL with
/// [`NOT_RECORDED_NOTE`] when its test wrote none.
pub const GATED: [Gated; 5] = [
    ROUND_TRIP,
    SESSION_HEADERS,
    REFORMAT_FRAME_RATE,
    SOFTWARE_ADAPTER,
    DRR_FRAME_RATE,
];

/// A measurement's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Within its limit.
    Pass,
    /// Over its limit: the gate fails.
    Fail,
    /// Not measured here, and why is in the note: neither a pass nor a
    /// failure.
    NotRun,
}

impl State {
    /// As the report shows it.
    pub fn label(self) -> &'static str {
        match self {
            State::Pass => "PASS",
            State::Fail => "FAIL",
            State::NotRun => "NOT RUN",
        }
    }

    /// As a measurement's file holds it.
    fn key(self) -> &'static str {
        match self {
            State::Pass => "pass",
            State::Fail => "fail",
            State::NotRun => "not-run",
        }
    }

    fn of_key(key: &str) -> Option<State> {
        [State::Pass, State::Fail, State::NotRun]
            .into_iter()
            .find(|state| state.key() == key)
    }

    /// Pass when `passed`, else Fail.
    pub fn of(passed: bool) -> State {
        if passed { State::Pass } else { State::Fail }
    }
}

/// One measurement of the gate, or a figure reported beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// Its file's name without `.json`, which also orders the report.
    pub id: String,
    /// What it measures, as the report names it.
    pub name: String,
    /// Its value, when it was measured.
    pub value: Option<f64>,
    /// The value's unit, such as *s* or *fps*.
    pub unit: String,
    /// Its limit, as the report shows it, such as *< 5 s*.
    pub limit: String,
    /// Its outcome.
    pub state: State,
    /// Anything more: why it was not run, what failed, what it stood in
    /// for.
    pub note: String,
    /// Whether it is one of requirement 1.15's measurements, which decide
    /// the gate; otherwise a figure reported beside them.
    pub gated: bool,
    /// The operating system and architecture it ran on.
    pub platform: String,
    /// The build profile: *release* or *debug*.
    pub profile: String,
    /// The graphics adapter it ran on, when it used one.
    pub adapter: Option<String>,
    /// The pipeline run it ran in, such as *Schedule*, or `None` outside a
    /// pipeline.
    pub ci: Option<String>,
}

impl Measurement {
    /// Measurement `id`, `name`, in `unit`, against `limit`, of the gate
    /// when `gated`: not run yet, on this platform and build profile, with
    /// the pipeline run from the environment.
    pub fn new(id: &str, name: &str, unit: &str, limit: &str, gated: bool) -> Measurement {
        Measurement {
            id: id.to_owned(),
            name: name.to_owned(),
            value: None,
            unit: unit.to_owned(),
            limit: limit.to_owned(),
            state: State::NotRun,
            note: String::new(),
            gated,
            platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            profile: profile().to_owned(),
            adapter: None,
            ci: ci_run(
                std::env::var("BUILD_REASON").ok().as_deref(),
                std::env::var("TF_BUILD").ok().as_deref(),
            ),
        }
    }

    /// Gate measurement `gate`: see [`Measurement::new`].
    pub fn of_gate(gate: &Gated) -> Measurement {
        Measurement::new(gate.id, gate.name, gate.unit, gate.limit, true)
    }

    /// Itself with `value`, judged by `passed`.
    pub fn judged(mut self, value: f64, passed: bool) -> Measurement {
        self.value = Some(value);
        self.state = State::of(passed);
        self
    }

    /// Itself with `value`, reported only: it passes whatever it is.
    pub fn reported(mut self, value: f64) -> Measurement {
        self.value = Some(value);
        self.state = State::Pass;
        if self.note.is_empty() {
            self.note = REPORTED_NOTE.to_owned();
        }
        self
    }

    /// Itself not run, because of `why`.
    pub fn not_run(mut self, why: &str) -> Measurement {
        self.value = None;
        self.state = State::NotRun;
        self.note = why.to_owned();
        self
    }

    /// Itself with `note`, after any it has.
    pub fn with_note(mut self, note: &str) -> Measurement {
        if !note.is_empty() {
            if !self.note.is_empty() {
                self.note.push_str("; ");
            }
            self.note.push_str(note);
        }
        self
    }

    /// Itself on the adapter `adapter`.
    pub fn on_adapter(mut self, adapter: &str) -> Measurement {
        self.adapter = Some(adapter.to_owned());
        self
    }

    /// As its file holds it.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "value": self.value,
            "unit": self.unit,
            "limit": self.limit,
            "state": self.state.key(),
            "note": self.note,
            "gated": self.gated,
            "platform": self.platform,
            "profile": self.profile,
            "adapter": self.adapter,
            "ci": self.ci,
        })
    }

    /// The measurement a file holds, or why it is not one.
    pub fn from_json(value: &Value) -> Result<Measurement, String> {
        let text = |key: &str| -> Result<String, String> {
            value[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("no `{key}`"))
        };
        let optional = |key: &str| value[key].as_str().map(str::to_owned);
        let state = State::of_key(&text("state")?).ok_or("an unknown `state`")?;
        Ok(Measurement {
            id: text("id")?,
            name: text("name")?,
            value: value["value"].as_f64(),
            unit: text("unit")?,
            limit: text("limit")?,
            state,
            note: optional("note").unwrap_or_default(),
            gated: value["gated"].as_bool().ok_or("no `gated`")?,
            platform: optional("platform").unwrap_or_default(),
            profile: optional("profile").unwrap_or_default(),
            adapter: optional("adapter"),
            ci: optional("ci"),
        })
    }

    /// Its value as the report shows it: to `decimals` places for its
    /// unit, or *—* when it was not measured.
    pub fn value_text(&self) -> String {
        match self.value {
            None => "—".to_owned(),
            Some(value) => {
                let decimals = match self.unit.as_str() {
                    "ms" | "s" => 2,
                    "fps" | "%" => 1,
                    "shades" => 0,
                    _ => 2,
                };
                if self.unit.is_empty() {
                    format!("{value:.decimals$}")
                } else {
                    format!("{value:.decimals$} {}", self.unit)
                }
            }
        }
    }

    /// The one line it prints to the test's log.
    pub fn line(&self) -> String {
        let mut line = format!(
            "pilot gate: {}: {} (limit {}): {}",
            self.name,
            self.value_text(),
            self.limit,
            self.state.label()
        );
        if !self.note.is_empty() {
            let _ = write!(line, " ({})", self.note);
        }
        line
    }
}

/// The build profile this crate was built in, which is the gate tests':
/// *release* or *debug*.
pub fn profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

/// Whether a timing taken in this build means anything: only in a release
/// build. A debug build's times are many times slower and never fail the
/// gate.
pub fn timing_valid() -> bool {
    !cfg!(debug_assertions)
}

/// What a timing test records in place of `measurement` when its timing
/// is not `valid`: NOT RUN with [`DEBUG_NOTE`]. `None` when it is valid
/// and the test goes on to measure.
pub fn timing_not_run(measurement: &Measurement, valid: bool) -> Option<Measurement> {
    (!valid).then(|| measurement.clone().not_run(DEBUG_NOTE))
}

/// The pipeline run the gate ran in: Azure Pipelines' Build.Reason (such as
/// *Schedule* or *Manual*) when it gives one, else *pipeline* when
/// `TF_BUILD` says it ran in one, else `None`.
pub fn ci_run(build_reason: Option<&str>, tf_build: Option<&str>) -> Option<String> {
    match (build_reason, tf_build) {
        (Some(reason), _) if !reason.is_empty() => Some(reason.to_owned()),
        (_, Some(flag)) if flag.eq_ignore_ascii_case("true") => Some("pipeline".to_owned()),
        _ => None,
    }
}

/// How the report names the file at `path`, so it holds no path: from the
/// first of `folders` (each a folder and the name it goes by, empty for
/// none) the file is in, with `/` between folders, else by its file name
/// alone. A folder is matched as given and as the file system resolves
/// it, since the app may hold a file by either.
pub fn report_name(path: &Path, folders: &[(&Path, &str)]) -> String {
    for (folder, name) in folders {
        let relative = path
            .strip_prefix(folder)
            .map(Path::to_path_buf)
            .ok()
            .or_else(|| {
                let resolved = std::fs::canonicalize(folder).ok()?;
                path.strip_prefix(resolved).map(Path::to_path_buf).ok()
            });
        if let Some(relative) = relative {
            let relative = relative.to_string_lossy().replace('\\', "/");
            return if name.is_empty() {
                relative
            } else {
                format!("{name}/{relative}")
            };
        }
    }
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Writes `measurement` to `<id>.json` in `dir`, making the folder.
pub fn write_to(measurement: &Measurement, dir: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.json", measurement.id));
    let text = serde_json::to_string_pretty(&measurement.to_json()).map_err(io::Error::other)?;
    std::fs::write(&path, text)?;
    Ok(path)
}

/// Records `measurement` in `dir`, when there is one: see [`write_to`].
/// Prints its line to stderr either way, written straight to it, as the
/// test harness captures `eprintln!`, so it shows in the pipeline's log.
pub fn record_in(measurement: &Measurement, dir: Option<&Path>) -> io::Result<Option<PathBuf>> {
    use std::io::Write as _;
    let _ = io::stderr().write_all(format!("{}\n", measurement.line()).as_bytes());
    dir.map(|dir| write_to(measurement, dir)).transpose()
}

/// Records `measurement` in the folder [`REPORT_ENV`] names, or nowhere
/// when it is unset or empty: see [`record_in`].
pub fn record(measurement: &Measurement) -> io::Result<Option<PathBuf>> {
    let dir = std::env::var_os(REPORT_ENV).filter(|dir| !dir.is_empty());
    record_in(measurement, dir.as_deref().map(Path::new))
}

/// Every measurement recorded in `dir`, in the order of their ids; the
/// report's own files are passed over. Why not, when a file cannot be read
/// or is no measurement.
pub fn read_dir(dir: &Path) -> Result<Vec<Measurement>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("cannot read the folder: {e}"))?;
    let mut found = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.ends_with(".json") || name == REPORT_JSON {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
        let value: Value = serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
        found.push(Measurement::from_json(&value).map_err(|e| format!("{name}: {e}"))?);
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

/// `rows` with a FAIL row, noted [`NOT_RECORDED_NOTE`], for each of the
/// gate's measurements ([`GATED`]) none of them is: its test panicked
/// before it recorded, or never ran. In the order of their ids.
pub fn with_missing_gated(mut rows: Vec<Measurement>) -> Vec<Measurement> {
    for gate in &GATED {
        if !rows.iter().any(|row| row.id == gate.id) {
            let mut missing = Measurement::of_gate(gate);
            missing.state = State::Fail;
            missing.note = NOT_RECORDED_NOTE.to_owned();
            // Not the gate tests' build: this tool's own says nothing.
            missing.profile = String::new();
            rows.push(missing);
        }
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows
}

/// How many of `rows` have `state`.
fn count(rows: &[&Measurement], state: State) -> usize {
    rows.iter().filter(|row| row.state == state).count()
}

/// `text` safe in a Markdown table cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\r', '\n'], " ")
}

/// The distinct values `of` gives over `rows`, joined, or *—*.
fn distinct(rows: &[Measurement], of: impl Fn(&Measurement) -> Option<String>) -> String {
    let mut values: Vec<String> = Vec::new();
    for value in rows.iter().filter_map(of) {
        if !value.is_empty() && !values.contains(&value) {
            values.push(value);
        }
    }
    if values.is_empty() {
        "—".to_owned()
    } else {
        values.join(", ")
    }
}

/// A table of `rows`, one per measurement.
fn table(out: &mut String, rows: &[&Measurement]) {
    out.push_str("| Measurement | Value | Limit | Result | Adapter | Note |\n");
    out.push_str("| --- | --- | --- | --- | --- | --- |\n");
    for row in rows {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            cell(&row.name),
            cell(&row.value_text()),
            cell(&row.limit),
            row.state.label(),
            cell(row.adapter.as_deref().unwrap_or("—")),
            cell(&row.note),
        );
    }
}

/// The report of `rows` in Markdown: what it ran on, then the gate's
/// measurements and the figures reported beside them, each with its value,
/// limit and result.
pub fn markdown(rows: &[Measurement]) -> String {
    let gated: Vec<&Measurement> = rows.iter().filter(|row| row.gated).collect();
    let reported: Vec<&Measurement> = rows.iter().filter(|row| !row.gated).collect();
    let mut out = String::from("# Pilot gate (requirement 1.15)\n\n");
    let _ = writeln!(
        out,
        "Platform: {} · Build: {} · Adapter: {} · Pipeline run: {}\n",
        distinct(rows, |row| Some(row.platform.clone())),
        distinct(rows, |row| Some(row.profile.clone())),
        distinct(rows, |row| row.adapter.clone()),
        distinct(rows, |row| row.ci.clone()),
    );
    if rows.is_empty() {
        out.push_str("No measurement was recorded.\n");
        return out;
    }
    let _ = writeln!(
        out,
        "Gate: {} passed, {} failed, {} not run. A failed measurement fails the run.\n",
        count(&gated, State::Pass),
        count(&gated, State::Fail),
        count(&gated, State::NotRun),
    );
    table(&mut out, &gated);
    if !reported.is_empty() {
        out.push_str("\n## Reported beside the gate\n\nThese figures never fail the run.\n\n");
        table(&mut out, &reported);
    }
    out
}

/// The report of `rows` as JSON: every measurement as its file holds it,
/// and the gate's counts.
pub fn report_json(rows: &[Measurement]) -> Value {
    let gated: Vec<&Measurement> = rows.iter().filter(|row| row.gated).collect();
    json!({
        "requirement": "1.15",
        "passed": count(&gated, State::Pass),
        "failed": count(&gated, State::Fail),
        "not_run": count(&gated, State::NotRun),
        "measurements": rows.iter().map(Measurement::to_json).collect::<Vec<_>>(),
    })
}

/// Reads the measurements in `dir` and writes the report beside them:
/// [`REPORT_MD`] and [`REPORT_JSON`]. Gives the Markdown. A gate
/// measurement with no file is a FAIL row ([`with_missing_gated`]), so a
/// test that failed before it recorded still shows; a folder that is
/// missing is made, and the report has those four rows.
pub fn write_report(dir: &Path) -> Result<String, String> {
    let rows = if dir.exists() {
        read_dir(dir)?
    } else {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot make the folder: {e}"))?;
        Vec::new()
    };
    let rows = with_missing_gated(rows);
    let md = markdown(&rows);
    std::fs::write(dir.join(REPORT_MD), &md).map_err(|e| format!("{REPORT_MD}: {e}"))?;
    let json = serde_json::to_string_pretty(&report_json(&rows)).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(REPORT_JSON), json).map_err(|e| format!("{REPORT_JSON}: {e}"))?;
    Ok(md)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own under the system's temporary folder.
    fn temp(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gate-report-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn headers() -> Measurement {
        Measurement::new("2-headers", "Session headers load", "s", "< 5 s", true)
    }

    #[test]
    fn a_measurement_is_judged_reported_or_not_run() {
        let pass = headers().judged(3.2, 3.2 < 5.0);
        assert_eq!((pass.state, pass.value), (State::Pass, Some(3.2)));
        let fail = headers().judged(6.0, 6.0 < 5.0);
        assert_eq!(fail.state, State::Fail);
        let figure =
            Measurement::new("5-drag", "Drag step", "ms", "16 ms target", false).reported(40.0);
        assert_eq!(figure.state, State::Pass, "a figure never fails");
        assert_eq!(figure.note, REPORTED_NOTE);
        let skipped = headers().judged(1.0, true).not_run("no GPU runner");
        assert_eq!((skipped.state, skipped.value), (State::NotRun, None));
        assert_eq!(
            skipped.with_note("a").with_note("b").note,
            "no GPU runner; a; b"
        );
    }

    #[test]
    fn the_median_is_the_middle_value_whatever_the_order() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[4.0]), Some(4.0));
        assert_eq!(median(&[6.19, 2.10, 2.30]), Some(2.30));
        assert_eq!(median(&[3.0, 1.0, 4.0, 2.0]), Some(2.5));
    }

    #[test]
    fn one_slow_load_passes_the_header_gate_and_a_slowdown_in_most_fails_it() {
        // Run 810's macOS agent: one load slow by chance.
        let chance = [2.10, 6.19, 2.30];
        let value = median(&chance).unwrap();
        assert_eq!(headers().judged(value, value < 5.0).state, State::Pass);
        // A real slowdown shows in most loads, and still fails.
        let slower = [5.40, 2.20, 5.90];
        let value = median(&slower).unwrap();
        assert_eq!(headers().judged(value, value < 5.0).state, State::Fail);
        assert_eq!(
            SESSION_HEADERS_LOADS % 2,
            1,
            "an odd count has one middle load"
        );
    }

    #[test]
    fn the_median_note_gives_every_timing_in_order() {
        assert_eq!(
            median_note("loads", &[2.1, 6.19, 2.3]),
            "median of 3 loads: 2.10 s, 6.19 s, 2.30 s"
        );
    }

    #[test]
    fn a_debug_build_records_its_timings_as_not_run() {
        let skipped = timing_not_run(&headers(), false).unwrap();
        assert_eq!(skipped.state, State::NotRun);
        assert_eq!(skipped.note, DEBUG_NOTE);
        assert_eq!(timing_not_run(&headers(), true), None);
        assert_eq!(timing_valid(), profile() == "release");
    }

    #[test]
    fn the_pipeline_run_comes_from_build_reason_else_tf_build() {
        assert_eq!(
            ci_run(Some("Schedule"), Some("True")).as_deref(),
            Some("Schedule")
        );
        assert_eq!(ci_run(None, Some("True")).as_deref(), Some("pipeline"));
        assert_eq!(ci_run(Some(""), None), None);
        assert_eq!(ci_run(None, None), None);
    }

    #[test]
    fn a_measurement_survives_its_file() {
        let measured = headers()
            .judged(3.25, true)
            .on_adapter("llvmpipe")
            .with_note("2,500 files");
        let back = Measurement::from_json(&measured.to_json()).unwrap();
        assert_eq!(back, measured);
        let not_run = headers().not_run(DEBUG_NOTE);
        assert_eq!(Measurement::from_json(&not_run.to_json()).unwrap(), not_run);
        assert!(Measurement::from_json(&json!({"id": "x"})).is_err());
    }

    #[test]
    fn recording_writes_its_file_before_anything_else_and_nothing_without_a_folder() {
        let dir = temp("record");
        let failed = headers().judged(9.0, false);
        let written = record_in(&failed, Some(&dir)).unwrap().unwrap();
        assert_eq!(written, dir.join("2-headers.json"));
        assert_eq!(
            read_dir(&dir).unwrap(),
            vec![failed],
            "a failure is recorded"
        );
        assert_eq!(record_in(&headers(), None).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_report_shows_pass_fail_and_not_run_rows_and_the_figures_apart() {
        let rows = vec![
            Measurement::new("1-round-trip", "Round trip", "%", "100 %", true).judged(100.0, true),
            headers().judged(6.5, false),
            Measurement::new("3-fps", "Reformats | drag", "fps", "≥ 30 fps", true)
                .not_run("no GPU runner"),
            Measurement::new("5-drag", "Drag step", "ms", "16 ms target", false)
                .reported(12.0)
                .on_adapter("llvmpipe"),
        ];
        let md = markdown(&rows);
        assert!(
            md.contains("| Round trip | 100.0 % | 100 % | PASS |"),
            "{md}"
        );
        assert!(
            md.contains("| Session headers load | 6.50 s | < 5 s | FAIL |"),
            "{md}"
        );
        assert!(
            md.contains("| Reformats \\| drag | — | ≥ 30 fps | NOT RUN | — | no GPU runner |"),
            "{md}"
        );
        assert!(md.contains("Gate: 1 passed, 1 failed, 1 not run."), "{md}");
        let figures = md.split("## Reported beside the gate").nth(1).unwrap();
        assert!(figures.contains("| Drag step | 12.00 ms | 16 ms target | PASS | llvmpipe |"));
        assert!(md.contains("Adapter: llvmpipe"));
        let json = report_json(&rows);
        assert_eq!(
            (json["passed"].clone(), json["failed"].clone()),
            (json!(1), json!(1))
        );
        assert_eq!(json["not_run"], json!(1));
        assert_eq!(json["measurements"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn the_report_is_written_beside_the_measurements_in_id_order() {
        let dir = temp("report");
        // A failed row: the report is still written, and the binary exits
        // 0, as the failing test already failed the run.
        write_to(&headers().judged(6.0, false), &dir).unwrap();
        write_to(
            &Measurement::new("1-round-trip", "Round trip", "%", "100 %", true).judged(100.0, true),
            &dir,
        )
        .unwrap();
        let md = write_report(&dir).unwrap();
        assert!(md.find("Round trip").unwrap() < md.find("Session headers").unwrap());
        assert_eq!(std::fs::read_to_string(dir.join(REPORT_MD)).unwrap(), md);
        // Run again, the report's own JSON is not read as a measurement.
        assert_eq!(write_report(&dir).unwrap(), md);
        let _ = std::fs::remove_dir_all(&dir);
        // No folder, as when the gate step never ran: every gate row is a
        // FAIL, not an empty report.
        let missing = temp("missing");
        let md = write_report(&missing).unwrap();
        assert!(md.contains("Gate: 0 passed, 5 failed, 0 not run."), "{md}");
        let _ = std::fs::remove_dir_all(&missing);
    }

    #[test]
    fn a_gate_measurement_with_no_file_is_a_failed_row() {
        // The round trip panicked before it recorded; the others did.
        let recorded = vec![
            Measurement::of_gate(&SESSION_HEADERS).judged(1.5, true),
            Measurement::of_gate(&REFORMAT_FRAME_RATE).not_run("no GPU runner"),
            Measurement::of_gate(&SOFTWARE_ADAPTER).judged(40.0, true),
            Measurement::new("5-drag", "Drag step", "ms", "16 ms target", false).reported(12.0),
            Measurement::of_gate(&DRR_FRAME_RATE).not_run("no GPU runner"),
        ];
        let rows = with_missing_gated(recorded.clone());
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].id, ROUND_TRIP.id, "in id order");
        assert_eq!(
            (rows[0].state, rows[0].gated, rows[0].note.as_str()),
            (State::Fail, true, NOT_RECORDED_NOTE)
        );
        assert_eq!(
            &rows[1..],
            &recorded[..],
            "recorded rows are kept as they are"
        );
        let md = markdown(&rows);
        assert!(md.contains("Gate: 2 passed, 1 failed, 2 not run."), "{md}");
        assert!(
            md.contains(&format!(
                "| {} | — | 100 % | FAIL | — | {NOT_RECORDED_NOTE} |",
                ROUND_TRIP.name
            )),
            "{md}"
        );
        // Every gate row there already: nothing is added.
        assert_eq!(with_missing_gated(rows.clone()), rows);
    }

    // PR 411's review: the round-trip measurement names each file without
    // its path, the third-party corpus's too.
    #[test]
    fn a_file_is_named_from_its_folder_and_never_by_its_path() {
        let dir = temp("names");
        let third_party = dir.join("corpus").join("third-party");
        std::fs::create_dir_all(third_party.join("vendor")).unwrap();
        let synthetic = dir.join("synthetic");
        let folders = [
            (synthetic.as_path(), ""),
            (third_party.as_path(), "third-party"),
        ];
        let name = |path: &Path| report_name(path, &folders);
        assert_eq!(
            name(&synthetic.join("good").join("ct-001.dcm")),
            "good/ct-001.dcm"
        );
        let file = third_party.join("vendor").join("rt.dcm");
        assert_eq!(name(&file), "third-party/vendor/rt.dcm");
        // Given with `..` in it, as `third_party_dir` gives it, and the
        // file by the path the file system resolves.
        let roundabout = dir
            .join("corpus")
            .join("..")
            .join("corpus")
            .join("third-party");
        let resolved = std::fs::canonicalize(third_party.join("vendor"))
            .unwrap()
            .join("rt.dcm");
        assert_eq!(
            report_name(&resolved, &[(roundabout.as_path(), "third-party")]),
            "third-party/vendor/rt.dcm"
        );
        // In none of them: its file name alone.
        let elsewhere = dir.join("elsewhere").join("x.dcm");
        assert_eq!(name(&elsewhere), "x.dcm");
        for named in [name(&file), name(&elsewhere)] {
            assert!(!named.contains(&*dir.to_string_lossy()), "{named}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
