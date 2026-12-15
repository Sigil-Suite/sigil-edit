// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pilot gate for Sigil (requirement 1.15, SE-74), checked at the end
//! of M3: each measurement is a test of its own, so one failure does not
//! hide the others, and each records its value, limit and PASS, FAIL or
//! NOT RUN for the nightly run's report (`gate.rs`, `tools/gate-report`)
//! before it asserts.
//!
//! The gate's measurements:
//!
//! 1. Every file of the test corpus (the synthetic corpus and
//!    `corpus/third-party`), opened and written without edits, is
//!    byte-identical to its original.
//! 2. The generated 2,500-image session's headers load, with the patient
//!    tree complete, in under 5 s.
//! 3. Orthogonal reformats of a 512 × 512 × 300 planning CT redraw at 30
//!    fps or more while the crosshair is dragged for 10 s: on a GPU only,
//!    and outside the pipeline. On a software adapter, none, or in a
//!    pipeline run it is NOT RUN ("no GPU runner"): the pipeline's agents
//!    are not the reference GPU, and the owner measures it by hand on it
//!    with `SIGILEDIT_GATE_REQUIRE_GPU=1`, which makes a run without a GPU
//!    fail instead.
//! 4. A CT series renders in the graphics view with the software adapter
//!    forced: on a pipeline agent, the stand-in for a hospital PC over
//!    remote desktop. macOS has no software adapter (Metal has none), and
//!    the remote-desktop target is a Windows PC, so it is NOT RUN there.
//! 5. The beam's-eye view's DRR background (11.13, SE-79) redraws while the
//!    arc is stepped for 10 s over the pilot CT: measured and reported,
//!    with no minimum, as its target is still open. Like the reformats'
//!    frame rate it needs a GPU outside the pipeline: elsewhere it is NOT
//!    RUN, and the owner measures it by hand on the reference GPU.
//!
//! Beside them, three figures the owner asked for with the speed fixes are
//! reported and never fail the run: a reformat drag step, a tag edit with a
//! large RT Structure Set shown, and a pan with the dose shown.
//!
//! Timings are valid only in a release build: built in debug, they are NOT
//! RUN. They are taken one test at a time, so no test's work slows
//! another's. Run the gate with
//! `SIGILEDIT_GATE_REPORT=<folder> cargo test -p sigiledit --release --test e2e -- --include-ignored --test-threads=1 pilot_gate::`,
//! then `cargo run -p gate-report -- <folder>` for the report.
//!
//! Nothing is written outside the tests' temporary folders.

use std::time::{Duration, Instant};

use sigiledit::Session;
use sigiledit_model::{CommandKind, Edit, ElementPath, FileId, Location, Source};
use sigiledit_render::{AdapterKind, RenderError, Renderer, RendererOptions};
use sigiledit_save::{ClashPolicy, Layout, SaveMode, SaveOptions, StdSaveFs};
use slint::SharedString;
use slint::platform::Key;
use test_corpus::{DEFAULT_SEED, LARGE_RTSTRUCT, SessionSpec};

use crate::gate::{
    Measurement, State, TempDir, files_under, mean_ms, open_window, record, record_and_check,
    show_series, third_party_dir, timing_not_run, timing_valid,
};

/// The note of the software-adapter test on a pipeline agent.
const STAND_IN: &str = "ran on a CI runner as a stand-in for a remote-desktop session";

/// The frame rates' measurement window: the reformats' and the DRR's.
const DRAG_SECONDS: f64 = 10.0;

/// The pointer events a second the frame-rate test gives, as a mouse does.
const POINTER_HZ: f64 = 60.0;

/// A pointer event of `kind` (0 down, 1 up, 2 move) of the left button at
/// `x`, `y` in the Axial view, as its viewport passes it on.
fn pointer(session: &Session, kind: i32, x: f32, y: f32) {
    session
        .window()
        .invoke_graphics_view_pointer(0, kind, 0, x, y, false, false, false, false, false);
}

/// The Axial view's centre, where the crosshair starts over a fitted image.
fn axial_centre(session: &Session) -> (f32, f32) {
    let window = session.window();
    (
        window.get_graphics_native_width() / 2.0,
        window.get_graphics_native_height() / 2.0,
    )
}

/// The pilot CT (`SessionSpec::PILOT_CT`) written to `dir`.
fn write_pilot_ct(dir: &TempDir) {
    let written = test_corpus::write_files(
        test_corpus::session_files(DEFAULT_SEED, &SessionSpec::PILOT_CT),
        &dir.0,
    )
    .expect("the pilot CT is written");
    assert_eq!(written, SessionSpec::PILOT_CT.file_count());
}

/// The pilot CT in `dir` opened, and its planning CT shown in the Graphics
/// tab; with `no_renderer`, with no renderer, so a draw does only the
/// app's own work (resampling, overlays) and renders nothing.
fn open_written_pilot_ct(dir: &TempDir, no_renderer: bool) -> Session {
    let session = open_window();
    if no_renderer {
        session.set_renderer_start(Box::new(|| Err(RenderError::NoAdapter)));
    }
    session.open_paths(vec![dir.0.clone()]);
    show_series(&session, "CT-Sim");
    session
}

/// The pilot CT written to `dir`, opened, and its planning CT shown in the
/// Graphics tab with the app's renderer.
fn open_pilot_ct(dir: &TempDir) -> Session {
    write_pilot_ct(dir);
    open_written_pilot_ct(dir, false)
}

/// The adapter's name, and *(software)* after a software one's.
fn adapter_text(name: &str, kind: AdapterKind) -> String {
    if kind == AdapterKind::Software {
        format!("{name} (software)")
    } else {
        name.to_owned()
    }
}

// Requirement 1.15: unedited files round-trip byte-identical for 100% of
// the test corpus. Each file is opened and written with the app's own
// planner and writer (File › Write Copies… with *Also copy the unedited
// files*, as `copies_confirmed` writes them): Save itself writes nothing
// with no edit pending.
#[test]
#[ignore = "e2e"]
fn e2e_gate_corpus_round_trips_byte_identical() {
    let mut measurement = Measurement::of_gate(&gate_report::ROUND_TRIP);
    let dir = TempDir::new("round-trip");
    let synthetic = dir.join(&["corpus"]);
    test_corpus::write_files(test_corpus::generate(DEFAULT_SEED).files, &synthetic)
        .expect("the synthetic corpus is written");
    let third_party_root = third_party_dir();
    let third_party: Vec<_> = third_party_root
        .as_deref()
        .map(files_under)
        .unwrap_or_default();
    let mut paths = vec![synthetic.clone()];
    paths.extend(third_party.iter().cloned());

    let session = open_window();
    session.open_paths(paths);
    let output = dir.join(&["copies"]);
    // The original's bytes, or where they are, and its copy, each with its
    // name in the report.
    enum Original {
        Disk(std::path::PathBuf),
        Bytes(std::sync::Arc<[u8]>),
    }
    let (pairs, opened, skipped) = {
        let workspace = session.workspace();
        let opened = workspace.files().len();
        let mut options = SaveOptions::new("2026-12-10");
        options.mode = SaveMode::Copies;
        options.output_folder = Some(output.clone());
        options.layout = Layout::MirrorSource;
        options.include_unedited = true;
        options.clash = ClashPolicy::Overwrite;
        options.export_change_log = false;
        let plan = sigiledit_save::plan(&workspace, &options, &StdSaveFs);
        assert!(plan.can_execute(), "the copies can be written");
        // A file silently left out of the write cannot read as 100%.
        assert_eq!(plan.unedited_count, opened, "every open file is copied");
        assert_eq!(plan.entries.len(), opened);
        sigiledit_save::execute(&plan, &workspace, &StdSaveFs, None)
            .expect("the copies are written");
        let pairs: Vec<(String, Original, std::path::PathBuf)> = plan
            .entries
            .iter()
            .map(|entry| {
                let (name, original) = match &entry.source {
                    Location::Disk(path) => {
                        // Named from its corpus folder: the report holds no
                        // path.
                        let mut folders = vec![(synthetic.as_path(), "")];
                        if let Some(dir) = &third_party_root {
                            folders.push((dir.as_path(), "third-party"));
                        }
                        let name = gate_report::report_name(path, &folders);
                        (name, Original::Disk(path.clone()))
                    }
                    Location::ZipEntry {
                        archive,
                        entry: name,
                    } => {
                        let bytes = workspace
                            .get(entry.file)
                            .and_then(|open| open.bytes.clone())
                            .expect("a zip entry's bytes are kept");
                        let archive = archive.file_name().unwrap_or_default().to_string_lossy();
                        (format!("{archive}/{name}"), Original::Bytes(bytes))
                    }
                };
                (name, original, entry.target.clone())
            })
            .collect();
        (pairs, opened, workspace.skipped_count())
    };
    // Every handle is closed: compare bytes, not paths.
    let mut differ = Vec::new();
    for (name, original, copy) in &pairs {
        let original = match original {
            Original::Disk(path) => std::fs::read(path).expect("the original is read"),
            Original::Bytes(bytes) => bytes.to_vec(),
        };
        let copy = std::fs::read(copy).unwrap_or_default();
        if copy != original {
            differ.push(name.clone());
        }
    }
    let identical = opened - differ.len();
    let percent = if opened == 0 {
        0.0
    } else {
        identical as f64 * 100.0 / opened as f64
    };
    measurement = measurement
        .judged(percent, opened > 0 && differ.is_empty())
        .with_note(&format!(
            "{identical} of {opened} files identical; {skipped} not opened by the app \
             (not DICOM Part 10, invalid on purpose); {} third-party files given",
            third_party.len()
        ));
    if !differ.is_empty() {
        let shown: Vec<&str> = differ.iter().take(20).map(String::as_str).collect();
        measurement = measurement.with_note(&format!("differ: {}", shown.join(", ")));
    }
    record_and_check(&measurement);
    drop(session);
}

// Requirement 1.15: headers for a full session (2,500 images) load in
// under 5 s, the patient tree complete. The SE-19 test
// (`open_session::typical_session_headers_load`) only reports the time.
// The session is loaded `SESSION_HEADERS_LOADS` times, each in a fresh
// window, and the median is judged: on a shared pipeline agent one load
// can be slow by chance (Bug 1092), and a slowdown shows in most loads.
#[test]
#[ignore = "e2e"]
fn e2e_gate_session_headers_load_under_5_s() {
    let measurement = Measurement::of_gate(&gate_report::SESSION_HEADERS);
    if let Some(not_run) = timing_not_run(&measurement, timing_valid()) {
        return record(&not_run);
    }
    let dir = TempDir::new("session");
    let written = test_corpus::write_files(
        test_corpus::session_files(DEFAULT_SEED, &SessionSpec::TYPICAL),
        &dir.0,
    )
    .expect("the session is written");
    assert_eq!(written, 2_500);

    let mut seconds = Vec::new();
    let mut complete = true;
    for _ in 0..gate_report::SESSION_HEADERS_LOADS {
        let session = open_window();
        let start = Instant::now();
        session.open_paths(vec![dir.0.clone()]);
        seconds.push(start.elapsed().as_secs_f64());
        // The patient tree is complete: every file in it, as the status bar
        // counts it once the tree is built.
        complete &= session.workspace().files().len() == 2_500
            && session.window().get_status_left()
                == "1 patient · 1 study · 41 series · 2,500 instances"
            && session.window().get_skipped_title().is_empty();
        drop(session);
    }
    let median = gate_report::median(&seconds).expect("the session was loaded");
    let measurement = measurement
        .judged(median, complete && median < 5.0)
        .with_note(if complete {
            "2,500 files, 41 series"
        } else {
            "the patient tree was not complete"
        })
        .with_note(&gate_report::median_note("loads", &seconds));
    record_and_check(&measurement);
}

// Requirement 1.15: reformats stay interactive at 30 fps or more on a
// mid-range GPU. The crosshair is dragged in the Axial view for 10 s, a
// pointer move every 1/60 s as a mouse gives them, and every frame the
// renderer draws is counted. On a software adapter or none it is NOT RUN,
// unless `SIGILEDIT_GATE_REQUIRE_GPU=1`.
#[test]
#[ignore = "e2e"]
fn e2e_gate_reformats_stay_at_30_fps() {
    let measurement = Measurement::of_gate(&gate_report::REFORMAT_FRAME_RATE);
    let require_gpu = std::env::var(gate_report::REQUIRE_GPU_ENV).is_ok_and(|v| v == "1");
    if let Some(not_run) = timing_not_run(&measurement, timing_valid()) {
        record(&not_run);
        assert!(!require_gpu, "{}", not_run.note);
        return;
    }
    let gpu = Renderer::new(RendererOptions::default())
        .ok()
        .map(|renderer| {
            let adapter = renderer.adapter().clone();
            (
                adapter_text(&adapter.name, adapter.kind),
                renderer.is_software(),
            )
        });
    let in_pipeline = measurement.ci.is_some();
    let measurement = match gpu {
        Some((name, false)) if require_gpu || !in_pipeline => measurement.on_adapter(&name),
        Some((name, false)) => {
            // A pipeline agent's GPU, if it has one, is not the reference.
            let not_run = measurement
                .on_adapter(&name)
                .not_run("no GPU runner: a pipeline agent is not the reference GPU");
            return record(&not_run);
        }
        Some((name, true)) => {
            let not_run = measurement.on_adapter(&name).not_run("no GPU runner");
            let not_run = if require_gpu {
                Measurement {
                    state: State::Fail,
                    ..not_run
                }
            } else {
                not_run
            };
            return record_and_check(&not_run);
        }
        None => {
            let not_run = measurement.not_run("no GPU runner: no adapter");
            let not_run = if require_gpu {
                Measurement {
                    state: State::Fail,
                    ..not_run
                }
            } else {
                not_run
            };
            return record_and_check(&not_run);
        }
    };

    let dir = TempDir::new("frame-rate");
    let session = open_pilot_ct(&dir);
    let adapter = session.graphics_adapter().expect("the app renders");
    assert_ne!(adapter.kind, AdapterKind::Software, "the app chose the GPU");
    let (cx, cy) = axial_centre(&session);
    let radius = cx.min(cy) * 0.5;
    let frames_before = session.graphics_counts().frames;
    pointer(&session, 0, cx, cy);
    let start = Instant::now();
    let tick = Duration::from_secs_f64(1.0 / POINTER_HZ);
    let mut next = start;
    let mut step = 0u32;
    while start.elapsed().as_secs_f64() < DRAG_SECONDS {
        step += 1;
        let angle = f64::from(step) * 0.05;
        let (x, y) = (
            cx + radius * angle.cos() as f32,
            cy + radius * angle.sin() as f32,
        );
        pointer(&session, 2, x, y);
        next += tick;
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let frames = session.graphics_counts().frames - frames_before;
    pointer(&session, 1, cx, cy);
    let fps = frames as f64 / elapsed;
    let measurement = measurement.judged(fps, fps >= 30.0).with_note(&format!(
        "{frames} frames in {elapsed:.1} s, {step} pointer moves at {POINTER_HZ} Hz; \
         the app's own draw path, headless"
    ));
    record_and_check(&measurement);
}

// Requirement 11.13 (SE-79): the DRR background's redraw rate, about 10 a
// second hoped for on a mid-range GPU but not yet a limit. The arc's
// control points are stepped through and back over the pilot CT for 10 s,
// the beam's-eye view drawn with the DRR on at each, and every DRR the
// renderer draws is counted: reported, with no minimum. On a software
// adapter or none, or in the pipeline, it is NOT RUN, as the reformats'
// frame rate is, unless `SIGILEDIT_GATE_REQUIRE_GPU=1`.
#[test]
#[ignore = "e2e"]
fn e2e_gate_drr_frame_rate() {
    let measurement = Measurement::of_gate(&gate_report::DRR_FRAME_RATE);
    let require_gpu = std::env::var(gate_report::REQUIRE_GPU_ENV).is_ok_and(|v| v == "1");
    if let Some(not_run) = timing_not_run(&measurement, timing_valid()) {
        record(&not_run);
        assert!(!require_gpu, "{}", not_run.note);
        return;
    }
    let gpu = Renderer::new(RendererOptions::default())
        .ok()
        .map(|renderer| {
            let adapter = renderer.adapter().clone();
            (
                adapter_text(&adapter.name, adapter.kind),
                renderer.is_software(),
            )
        });
    let in_pipeline = measurement.ci.is_some();
    let failed_without_gpu = |not_run: Measurement| {
        if require_gpu {
            Measurement {
                state: State::Fail,
                ..not_run
            }
        } else {
            not_run
        }
    };
    let measurement = match gpu {
        Some((name, false)) if require_gpu || !in_pipeline => measurement.on_adapter(&name),
        Some((name, false)) => {
            // A pipeline agent's GPU, if it has one, is not the reference.
            let not_run = measurement
                .on_adapter(&name)
                .not_run("no GPU runner: a pipeline agent is not the reference GPU");
            return record(&not_run);
        }
        Some((name, true)) => {
            let not_run = measurement.on_adapter(&name).not_run("no GPU runner");
            return record_and_check(&failed_without_gpu(not_run));
        }
        None => {
            let not_run = measurement.not_run("no GPU runner: no adapter");
            return record_and_check(&failed_without_gpu(not_run));
        }
    };

    let dir = TempDir::new("drr-frame-rate");
    test_corpus::write_files(
        test_corpus::bev_session_of(DEFAULT_SEED, &SessionSpec::PILOT_CT),
        &dir.0,
    )
    .expect("the pilot CT and its arc are written");
    let session = open_window();
    session.open_paths(vec![dir.0.clone()]);
    let window = session.window();
    window.invoke_open_beams_eye();
    window.invoke_bev_choose_beam(2);
    window.invoke_bev_drr_show(true);
    let view = window.get_bev();
    if !view.drr_shown {
        let failed = measurement
            .judged(0.0, false)
            .with_note(&format!("the DRR was not drawn: {}", view.drr_reason));
        return record_and_check(&failed);
    }
    let adapter = session.graphics_adapter().expect("the app renders");
    assert_ne!(adapter.kind, AdapterKind::Software, "the app chose the GPU");
    let renders_before = session.drr_renders();
    let start = Instant::now();
    let mut forward = true;
    let mut steps = 0u32;
    while start.elapsed().as_secs_f64() < DRAG_SECONDS {
        let view = window.get_bev();
        if (forward && !view.can_next) || (!forward && !view.can_previous) {
            forward = !forward;
        }
        window.invoke_bev_step(forward);
        steps += 1;
    }
    let elapsed = start.elapsed().as_secs_f64();
    let renders = session.drr_renders() - renders_before;
    let fps = renders as f64 / elapsed;
    let measurement = measurement.judged(fps, true).with_note(&format!(
        "{renders} DRRs in {elapsed:.1} s, {steps} control-point steps, the header reading \"{}\"; \
         the app's whole redraw path, headless",
        window.get_bev().drr_rate
    ));
    record_and_check(&measurement);
}

// Requirement 1.15: graphics run on target machines, including a hospital
// PC over remote desktop, where software rendering is acceptable. The app
// is made to start its renderer on the software adapter, and a CT series
// must render through it.
#[test]
#[ignore = "e2e"]
fn e2e_gate_ct_renders_with_software_adapter() {
    let measurement = Measurement::of_gate(&gate_report::SOFTWARE_ADAPTER);
    let ci = measurement.ci.is_some();
    let measurement = measurement.with_note(if ci {
        STAND_IN
    } else {
        "ran outside CI; no remote-desktop session was tested"
    });
    let dir = TempDir::new("software");
    test_corpus::write_files(test_corpus::anisotropic_ct(DEFAULT_SEED), &dir.0)
        .expect("the CT is written");
    let session = open_window();
    session.set_renderer_start(Box::new(|| {
        sigiledit::graphics::start_renderer_with(RendererOptions {
            prefer_software: true,
        })
    }));
    session.open_paths(vec![dir.0.clone()]);
    let window = session.window();
    window.invoke_open_graphics();
    let Some(adapter) = session.graphics_adapter() else {
        if cfg!(target_os = "macos") {
            let not_run = measurement.not_run(
                "no software adapter on macOS (Metal has none); the remote-desktop target is a Windows PC",
            );
            return record(&not_run);
        }
        let failed = measurement.judged(0.0, false).with_note(&format!(
            "no software adapter: {}",
            window.get_graphics_note()
        ));
        return record_and_check(&failed);
    };
    let measurement = measurement.on_adapter(&adapter_text(&adapter.name, adapter.kind));
    window.invoke_graphics_choose_series(0);
    let shown = window.get_graphics_native_shown();
    // The coronal reformat runs along z, where the CT's values change: the
    // series renders when it shows several shades of grey.
    let shades = shades_of(&window.get_graphics_coronal_image());
    let native_drawn = shades_of(&window.get_graphics_native_image()) > 0;
    let passed = adapter.kind == AdapterKind::Software
        && shown
        && native_drawn
        && shades >= 3
        && !window.get_webgpu_missing();
    let mut measurement = measurement.judged(shades as f64, passed);
    if adapter.kind != AdapterKind::Software {
        measurement = measurement.with_note("the adapter was not a software one");
    }
    record_and_check(&measurement);
}

/// How many shades of grey `image` shows, but black and the overlays'
/// colours: none when nothing was drawn.
fn shades_of(image: &slint::Image) -> usize {
    let Some(buffer) = image.to_rgba8() else {
        return 0;
    };
    let mut shades = std::collections::BTreeSet::new();
    for pixel in buffer.as_slice() {
        if pixel.r == pixel.g && pixel.g == pixel.b && pixel.r > 0 {
            shades.insert(pixel.r);
        }
    }
    shades.len()
}

// The owner's decision on SE-70's review: a reformat drag step on a
// 512 × 512 × 300 CT, reported (its 16 ms target shown), never gating.
#[test]
#[ignore = "e2e"]
fn e2e_gate_figure_reformat_drag_step() {
    let measurement = Measurement::new(
        "5-reformat-drag-step",
        "A crosshair drag step resampling both reformats (512 × 512 × 300 CT)",
        "ms",
        "16 ms target, not gated",
        false,
    );
    if let Some(not_run) = timing_not_run(&measurement, timing_valid()) {
        return record(&not_run);
    }
    let dir = TempDir::new("drag-step");
    write_pilot_ct(&dir);
    // The app's own work alone, with no renderer, then the whole step on
    // the app's adapter.
    let (own, resampled, release_own) = drag_steps(&open_written_pilot_ct(&dir, true));
    let session = open_written_pilot_ct(&dir, false);
    let (step, _, release) = drag_steps(&session);
    let mut measurement = measurement.reported(step).with_note(&format!(
        "mean of 30 steps, each resampling both reformats on a 2× coarser grid \
         ({resampled} resamples); resampling and overlays alone: {own:.1} ms; \
         the release, at full resolution: {release:.1} ms ({release_own:.1} ms alone)"
    ));
    if let Some(adapter) = session.graphics_adapter() {
        measurement = measurement.on_adapter(&adapter_text(&adapter.name, adapter.kind));
    }
    record(&measurement);
}

/// Drags the crosshair in `session`'s Axial view for 30 steps, each a frame
/// after the last so each resamples, then releases it: the mean step and
/// the release, in ms, and the resamples of the steps.
fn drag_steps(session: &Session) -> (f64, u64, f64) {
    let now = std::rc::Rc::new(std::cell::Cell::new(0.0));
    let clock = now.clone();
    session.set_graphics_clock(std::rc::Rc::new(move || clock.get()));
    let (cx, cy) = axial_centre(session);
    pointer(session, 0, cx, cy);
    pointer(session, 2, cx + 10.0, cy + 10.0);
    let resamples = session.graphics_counts().resamples;
    let mut times = Vec::new();
    for step in 1..=30 {
        now.set(now.get() + 20.0);
        let at = Instant::now();
        pointer(session, 2, cx + 10.0 + step as f32, cy + 10.0 + step as f32);
        times.push(at.elapsed());
    }
    let resampled = session.graphics_counts().resamples - resamples;
    let at = Instant::now();
    pointer(session, 1, cx + 40.0, cy + 40.0);
    let release = at.elapsed().as_secs_f64() * 1000.0;
    (mean_ms(&times), resampled, release)
}

/// The open file whose path, with `/`, ends with `name`.
fn file_named(session: &Session, name: &str) -> FileId {
    session
        .workspace()
        .files()
        .iter()
        .find(|open| match &open.location {
            Location::Disk(path) => path.to_string_lossy().replace('\\', "/").ends_with(name),
            Location::ZipEntry { .. } => false,
        })
        .unwrap_or_else(|| panic!("{name} is open"))
        .id
}

// The owner's decision on SE-71's review: a tag edit with a large RT
// Structure Set shown in the Graphics tab, reported, never gating.
#[test]
#[ignore = "e2e"]
fn e2e_gate_figure_tag_edit_with_a_large_structure_set() {
    let measurement = Measurement::new(
        "6-tag-edit-large-rtstruct",
        "A tag edit to another file with a large RT Structure Set shown",
        "ms",
        "none",
        false,
    );
    if let Some(not_run) = timing_not_run(&measurement, timing_valid()) {
        return record(&not_run);
    }
    let dir = TempDir::new("tag-edit");
    // Without the session's own small structure set, the large one is the
    // set shown on the CT.
    let files = test_corpus::tag_tree_session(DEFAULT_SEED)
        .into_iter()
        .filter(|file| file.name != "rt/rtstruct-01.dcm");
    test_corpus::write_files(files, &dir.0).expect("the session is written");
    let session = open_window();
    session.open_paths(vec![dir.0.clone()]);
    show_series(&session, "CT-Sim");
    let large = file_named(&session, LARGE_RTSTRUCT);
    let cbct = file_named(&session, "cbct-01/cbct-001.dcm");
    let edit = |file: FileId, tag: u32, value: &str| {
        let at = Instant::now();
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(file, ElementPath::top(tag), value)],
                Source::User,
            )
            .expect("the edit is made");
        at.elapsed()
    };
    let unrelated: Vec<Duration> = (0..10)
        .map(|n| edit(cbct, 0x0008_103E, &format!("CBCT {n}")))
        .collect();
    let of_the_set: Vec<Duration> = (0..5)
        .map(|n| edit(large, 0x3006_0002, &format!("LARGE {n}")))
        .collect();
    let measurement = measurement
        .reported(mean_ms(&unrelated))
        .with_note(&format!(
            "mean of 10 edits of a CBCT tag; an edit of the structure set shown: {:.1} ms",
            mean_ms(&of_the_set)
        ));
    record(&measurement);
}

// The owner's decision on SE-72's review: a pan of a 512 × 512 CT with the
// dose shown, isodose lines and wash, reported, never gating.
#[test]
#[ignore = "e2e"]
fn e2e_gate_figure_pan_with_dose_shown() {
    let measurement = Measurement::new(
        "7-pan-with-dose",
        "A pan of a 512 × 512 CT with the dose's lines and wash shown",
        "ms",
        "none",
        false,
    );
    if let Some(not_run) = timing_not_run(&measurement, timing_valid()) {
        return record(&not_run);
    }
    let dir = TempDir::new("pan-dose");
    let session = open_pilot_ct(&dir);
    let window = session.window();
    // The dose plane lies on the first slice; the wash on, with the lines.
    let key = |text: SharedString, shift: bool| {
        window.invoke_graphics_view_key(0, text, shift, false, false, false)
    };
    key(SharedString::from(Key::Home), false);
    if !window.get_graphics_dose().wash {
        window.invoke_graphics_dose_wash_toggled();
    }
    let dose_shown = window.get_graphics_dose().present;
    let mut times = Vec::new();
    for step in 0..30 {
        let direction = if step % 2 == 0 {
            Key::RightArrow
        } else {
            Key::LeftArrow
        };
        let at = Instant::now();
        key(SharedString::from(direction), true);
        times.push(at.elapsed());
    }
    let mut measurement = measurement
        .reported(mean_ms(&times))
        .with_note(if dose_shown {
            "mean of 30 pans of the Axial view, Shift + arrow"
        } else {
            "mean of 30 pans of the Axial view; no dose was shown"
        });
    if let Some(adapter) = session.graphics_adapter() {
        measurement = measurement.on_adapter(&adapter_text(&adapter.name, adapter.kind));
    }
    record(&measurement);
}
