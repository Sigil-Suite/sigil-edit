// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The screenshots of the Instructions for Use (story 1052), drawn headless:
//! the app at each step the IFU's reader follows, in the light theme at
//! 1440 × 900, on the HNC_001-shaped patient (`test_corpus::hnc_session`)
//! written to a temporary folder. Slint's software renderer draws each
//! window on the testing backend, and the Graphics tab's views are drawn on
//! wgpu's software adapter, so nothing is shown on the screen and no
//! desktop input is used: the test drives the window through its callbacks
//! and synthetic events.
//!
//! Without `SIGILEDIT_IFU_SHOTS`, it draws every screen and checks that the
//! committed picture of each is there at the same size, so a screen that
//! no longer draws fails the build. With `SIGILEDIT_IFU_SHOTS=1`, it writes
//! the pictures into `docs/ifu/images/`, replacing those there:
//!
//! ```sh
//! SIGILEDIT_IFU_SHOTS=1 cargo test -p sigiledit --test integration_ifu_screenshots
//! ```
//!
//! Fonts and the software renderers' output differ a little between
//! machines, so the pictures are not compared pixel by pixel. A process
//! sets Slint's platform once, so this file holds one test. The desktop
//! builds only: the web build draws Graphics through the browser's WebGPU,
//! and has no job history.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use sigiledit::Session;
use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::{SettingsStore, SharedSettings, UiSettings};
use sigiledit::theme::ThemeChoice;
use sigiledit::ui::{AppWindow, MainView, Motion, PatientTreeRow, TagTableRow, TreeRowKind};
use sigiledit_render::{RenderError, Renderer, RendererOptions};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalSize, Model, SharedString};
use test_corpus::{DEFAULT_SEED, HncSpec, hnc_session_files};

/// The size every screenshot is drawn at, in logical pixels at scale 1.
const WIDTH: u32 = 1440;
const HEIGHT: u32 = 900;

/// The variable that has the test write the pictures.
const REDRAW: &str = "SIGILEDIT_IFU_SHOTS";

/// Where the pictures are kept: `docs/ifu/images`.
fn images_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root")
        .join("docs")
        .join("ifu")
        .join("images")
}

/// A folder for this run, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-ifu-shots-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What the run drew, and whether it writes the pictures.
struct Shots {
    redraw: bool,
    drawn: Vec<String>,
}

/// A rectangle of a picture to mark with a numbered label, in pixels.
#[derive(Clone, Copy)]
struct Region {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

/// A region outlined, with its number's badge centred at `badge`, a place
/// where it hides nothing the reader needs.
#[derive(Clone, Copy)]
struct Label {
    region: Region,
    badge: (f32, f32),
}

impl Region {
    /// A label for the region, its badge at `(dx, dy)` from its top left
    /// corner, or from its right or bottom edge where negative.
    fn badge_at(self, dx: f32, dy: f32) -> Label {
        let x = if dx < 0.0 {
            self.x + self.width + dx
        } else {
            self.x + dx
        };
        let y = if dy < 0.0 {
            self.y + self.height + dy
        } else {
            self.y + dy
        };
        Label {
            region: self,
            badge: (x, y),
        }
    }
}

/// The region of the element labelled `label`.
fn region(window: &AppWindow, label: &str) -> Region {
    let element = find(window, label);
    let (at, size) = (element.absolute_position(), element.size());
    Region {
        x: at.x,
        y: at.y,
        width: size.width,
        height: size.height,
    }
}

impl Shots {
    /// Draws `window` as it is now and keeps it as `name`, with each of
    /// `labels` outlined and numbered from 1.
    fn take(&mut self, window: &slint::Window, name: &str, labels: &[Label]) {
        for _ in 0..3 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(400));
            slint::platform::update_timers_and_animations();
        }
        assert_eq!(window.scale_factor(), 1.0, "drawn at scale 1");
        let shot = window.take_snapshot().expect("a snapshot");
        assert_eq!(
            (shot.width(), shot.height()),
            (WIDTH, HEIGHT),
            "{name} is drawn at {WIDTH} × {HEIGHT}"
        );
        let mut rgba = shot.as_bytes().to_vec();
        for (index, label) in labels.iter().enumerate() {
            mark(&mut rgba, *label, index + 1);
        }
        let path = images_dir().join(format!("{name}.png"));
        if self.redraw {
            write_png(&path, &rgba);
        } else {
            let bytes = std::fs::read(&path)
                .unwrap_or_else(|e| panic!("{}: {e}; redraw with {REDRAW}=1", path.display()));
            assert_eq!(
                png_size(&bytes),
                Some((WIDTH, HEIGHT)),
                "{} is a {WIDTH} × {HEIGHT} PNG",
                path.display()
            );
        }
        self.drawn.push(format!("{name}.png"));
    }
}

/// The width and height a PNG's header gives.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    Some((word(16), word(20)))
}

/// Writes `rgba` as an opaque PNG of the screenshot's size.
fn write_png(path: &Path, rgba: &[u8]) {
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, _]| [r, g, b])
        .collect();
    let file = std::fs::File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().expect("the PNG header");
    writer.write_image_data(&rgb).expect("the PNG data");
    writer.finish().expect("the PNG is written");
}

/// The labels' colour: the app's accent, purple.
const LABEL: [u8; 3] = [0x80, 0x00, 0x80];

/// The digits 1 to 9, 3 × 5 cells each, a row of bits per line.
const DIGITS: [[u8; 5]; 9] = [
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// Sets the pixel at `(x, y)` of `rgba` to `colour`, if it is in the
/// picture.
fn put(rgba: &mut [u8], x: i32, y: i32, colour: [u8; 3]) {
    if x < 0 || y < 0 || x >= WIDTH as i32 || y >= HEIGHT as i32 {
        return;
    }
    let at = (y as usize * WIDTH as usize + x as usize) * 4;
    rgba[at..at + 3].copy_from_slice(&colour);
    rgba[at + 3] = 255;
}

/// Outlines the label's region in the label colour and puts its numbered
/// badge `n` where it says.
fn mark(rgba: &mut [u8], label: Label, n: usize) {
    let region = label.region;
    let (x0, y0) = (region.x.round() as i32 + 2, region.y.round() as i32 + 2);
    let (x1, y1) = (
        (region.x + region.width).round() as i32 - 3,
        (region.y + region.height).round() as i32 - 3,
    );
    for t in 0..2 {
        for x in x0..=x1 {
            put(rgba, x, y0 + t, LABEL);
            put(rgba, x, y1 - t, LABEL);
        }
        for y in y0..=y1 {
            put(rgba, x0 + t, y, LABEL);
            put(rgba, x1 - t, y, LABEL);
        }
    }
    // A disc of radius 11, then the digit, 3 px a cell, in white.
    let (cx, cy, r) = (
        label.badge.0.round() as i32,
        label.badge.1.round() as i32,
        11,
    );
    for y in -r..=r {
        for x in -r..=r {
            if x * x + y * y <= r * r {
                put(rgba, cx + x, cy + y, LABEL);
            }
        }
    }
    let digit = DIGITS[(n - 1).min(8)];
    let cell = 3;
    let (left, top) = (cx - 4, cy - 7);
    for (row, bits) in digit.iter().enumerate() {
        for column in 0..3 {
            if bits & (0b100 >> column) != 0 {
                for dy in 0..cell {
                    for dx in 0..cell {
                        put(
                            rgba,
                            left + column * cell + dx,
                            top + row as i32 * cell + dy,
                            [255, 255, 255],
                        );
                    }
                }
            }
        }
    }
}

/// The first element labelled `label`.
fn find(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("an element labelled {label:?}"))
}

/// Presses and releases `key`.
fn press(window: &slint::Window, key: impl Into<SharedString>) {
    let key = key.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text: key });
    slint::platform::update_timers_and_animations();
}

/// The patient tree's rows.
fn tree_rows(window: &AppWindow) -> Vec<PatientTreeRow> {
    window.get_tree_rows().iter().collect()
}

/// The first tree row that `matches`.
fn tree_row(window: &AppWindow, matches: impl Fn(&PatientTreeRow) -> bool) -> PatientTreeRow {
    tree_rows(window)
        .into_iter()
        .find(|row| matches(row))
        .unwrap_or_else(|| panic!("no such tree row: {:#?}", tree_rows(window)))
}

/// Opens the first series row of `modality`, as the tree's right column
/// gives it, if it is closed, and gives the series row.
fn open_series(window: &AppWindow, modality: &str) -> PatientTreeRow {
    let series = tree_row(window, |row| {
        row.kind == TreeRowKind::Series && row.right == modality
    });
    if series.has_caret && !series.open {
        window.invoke_tree_caret_clicked(series.index);
    }
    tree_row(window, |row| row.index == series.index)
}

/// The instance rows under the series row at `series`.
fn instances_of(window: &AppWindow, series: &PatientTreeRow) -> Vec<PatientTreeRow> {
    tree_rows(window)
        .into_iter()
        .skip(series.index as usize + 1)
        .take_while(|row| row.kind == TreeRowKind::Instance)
        .collect()
}

/// The tag table's first row named `name`.
fn tag_row(window: &AppWindow, name: &str) -> TagTableRow {
    window
        .get_tag_rows()
        .iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("no tag row {name:?}"))
}

/// Whether wgpu's software adapter is there, which draws the Graphics
/// tab's views.
fn software_adapter() -> bool {
    match Renderer::new(RendererOptions {
        prefer_software: true,
    }) {
        Ok(_) => true,
        Err(RenderError::NoAdapter) => false,
        Err(error) => panic!("no renderer: {error}"),
    }
}

/// The light theme's settings.
fn light() -> UiSettings {
    UiSettings {
        theme: ThemeChoice::Light,
        ..UiSettings::default()
    }
}

/// An opener that reads inline and opens no links.
fn opener() -> Opener {
    Opener {
        picker: Rc::new(NoPicker),
        loader: Loader::Inline,
        links: Rc::new(NoLinks),
        disk: Rc::new(sigiledit::disk::StdDisk),
    }
}

/// The first-launch statement, as a new user sees it.
fn first_launch(shots: &mut Shots, folder: &TempDir) {
    let store = SettingsStore::new(folder.0.join("settings.json"));
    store.save(&light()).expect("the settings are written");
    let launch = sigiledit::launch_with(Some(store), opener(), None).expect("the app launches");
    let statement = launch
        .statement()
        .expect("the statement shows on first launch");
    statement
        .window()
        .set_size(LogicalSize::new(WIDTH as f32, HEIGHT as f32));
    statement.show().expect("the statement shows");
    shots.take(statement.window(), "first-launch", &[]);
    statement.hide().expect("the statement hides");
}

/// The workspace on the HNC_001-shaped patient.
fn workspace(patient: &TempDir, data: &TempDir) -> Session {
    let settings = SharedSettings::default();
    settings.update(|settings| *settings = light());
    let session = sigiledit::build_session(settings, opener()).expect("the window opens");
    session.set_renderer_start(Box::new(|| {
        sigiledit::graphics::start_renderer_with(RendererOptions {
            prefer_software: true,
        })
    }));
    session.set_graphics_clock(Rc::new(|| 1_000.0));
    session.keep_change_logs(data.0.clone());
    let window = session.window();
    window
        .window()
        .set_size(LogicalSize::new(WIDTH as f32, HEIGHT as f32));
    window.show().expect("the window shows");
    // Lit and still, so every picture sees the dialogs' glow alike.
    window.global::<Motion>().set_reduced(true);
    session.open_paths(vec![patient.0.clone()]);
    session
}

/// A headless run's record, for Window › Job History.
fn record_job(data: &TempDir) {
    let store = sigiledit::jobs::JobStore::in_data_dir(&data.0);
    let mut report = sigiledit::jobs::RunReport::starting_now();
    report.add_client("Agent client");
    report.done("summarize_rt");
    report.done("dry_run");
    store.record(&report).expect("the job is recorded");
}

#[test]
fn the_ifu_screenshots_draw() {
    slint::platform::set_platform(Box::new(i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            mock_time: true,
            threading: false,
            renderer_name: Some("software".into()),
        },
    )))
    .expect("the testing backend with the software renderer");
    if !software_adapter() {
        // Graphics and the beam's-eye view draw nothing without it, as on
        // macOS: the pictures are drawn on Windows or Linux.
        eprintln!("not run: no software adapter on this machine");
        return;
    }
    let redraw = std::env::var(REDRAW).is_ok_and(|value| value == "1");
    let mut shots = Shots {
        redraw,
        drawn: Vec::new(),
    };
    if redraw {
        std::fs::create_dir_all(images_dir()).unwrap();
    }

    let settings = TempDir::new("settings");
    first_launch(&mut shots, &settings);

    let patient = TempDir::new("patient");
    test_corpus::write_files(hnc_session_files(DEFAULT_SEED, &HncSpec::FULL), &patient.0).unwrap();
    let data = TempDir::new("data");
    record_job(&data);
    let session = workspace(&patient, &data);
    let window = session.window();
    let shown = window.window();

    // The workspace: the plan selected in the tree, its tags in the tag
    // table, and the inspector.
    let plan = open_series(window, "RP");
    let plan_file = instances_of(window, &plan)
        .into_iter()
        .next()
        .expect("a plan");
    window.invoke_tree_row_clicked(plan_file.index);
    let menu_bar = {
        let views = region(window, "Views");
        Region {
            x: 0.0,
            y: 0.0,
            width: WIDTH as f32,
            height: region(window, "Patient panel").y.min(views.y),
        }
    };
    let tabs = region(window, "Views");
    let labels = [
        menu_bar.badge_at(-24.0, menu_bar.height / 2.0),
        region(window, "Patient panel").badge_at(-24.0, -24.0),
        // The five tabs, the badge just right of the last.
        Region {
            width: tabs.width + 40.0,
            ..tabs
        }
        .badge_at(tabs.width + 20.0, tabs.height / 2.0),
        region(window, "Tag panel").badge_at(300.0, 22.0),
        region(window, "Inspector").badge_at(24.0, -80.0),
        {
            let bar = region(window, "Status bar");
            bar.badge_at(bar.width / 2.0, bar.height / 2.0)
        },
    ];
    shots.take(shown, "workspace", &labels);

    // Editing a value in place: the plan's Series Description.
    let label = tag_row(window, "Series Description");
    window.invoke_tag_row_clicked(label.index);
    window.invoke_edit_value();
    window.invoke_value_edited("IMRT plan 1, 70 Gy".into());
    shots.take(shown, "edit-value", &[]);
    window.invoke_value_enter();

    // Edit › Add Element….
    window.invoke_add_element_requested();
    window.invoke_add_query_edited("Plan Intent".into());
    shots.take(shown, "add-element", &[]);
    window.set_add_open(false);

    // File › Save, then the same dialog writing copies.
    window.invoke_save_requested();
    shots.take(shown, "save-dialog", &[]);
    window.invoke_save_mode_chosen(true);
    shots.take(shown, "write-copies", &[]);
    window.invoke_save_cancelled();
    window.set_save_open(false);

    // The tree's right-click menu on the plan's series.
    let plan = tree_row(window, |row| row.index == plan.index);
    find(window, &plan.accessible).mock_single_click(PointerEventButton::Right);
    slint::platform::update_timers_and_animations();
    shots.take(shown, "tree-menu", &[]);
    press(shown, Key::Escape);

    // Edit › Find in All Files…, then Bulk Edit on the CT series.
    window.invoke_open_find();
    find(window, "Search all open files").set_accessible_value("IMRT");
    window.invoke_find_search("IMRT".into());
    shots.take(shown, "find-in-all-files", &[]);
    window.invoke_find_back();
    let ct = open_series(window, "CT");
    window.invoke_tree_bulk_edit(ct.index);
    window.invoke_bulk_element_edited("InstitutionName".into());
    window.invoke_bulk_value_edited("SYNTHETIC CENTRE".into());
    shots.take(shown, "bulk-edit", &[]);
    window.set_bulk_open(false);

    // View › Compliance on the whole patient, and its report's export.
    let patient_row = tree_row(window, |row| row.kind == TreeRowKind::Patient);
    window.invoke_tree_row_clicked(patient_row.index);
    window.invoke_open_compliance();
    shots.take(shown, "compliance", &[]);
    window.set_compliance_export_open(true);
    shots.take(shown, "compliance-report", &[]);
    window.set_compliance_export_open(false);

    // Compare: two slices of the CT, Pixel Data not compared.
    window.set_main_view(MainView::Tags);
    let ct = open_series(window, "CT");
    let slices = instances_of(window, &ct);
    window.invoke_tree_row_clicked(slices[0].index);
    window.invoke_tree_row_ctrl_clicked(slices[1].index);
    window.invoke_open_compare();
    shots.take(shown, "compare", &[]);
    window.invoke_compare_back();

    // File › De-identify… for the patient.
    let patient_row = tree_row(window, |row| row.kind == TreeRowKind::Patient);
    window.invoke_tree_row_clicked(patient_row.index);
    window.invoke_deidentify_requested();
    shots.take(shown, "de-identify", &[]);
    window.invoke_deid_cancelled();

    // Tools › Split Patient… on the plan.
    let plan = open_series(window, "RP");
    window.invoke_tree_row_clicked(plan.index);
    window.invoke_split_patient_requested();
    window.invoke_patient_field_edited(0, "SYN-HNC-0002".into());
    shots.take(shown, "patient-tools", &[]);
    window.set_patient_dialog_open(false);

    // Tools › Agent Access (MCP)…, and Window › Job History.
    window.invoke_agent_access_requested();
    shots.take(shown, "agent-access", &[]);
    window.set_agent_access_open(false);
    window.invoke_job_history_requested();
    shots.take(shown, "job-history", &[]);
    window.set_job_history_open(false);

    // View › Graphics with the structures and dose, then the beam's-eye
    // view with its DRR.
    window.invoke_open_graphics();
    assert_eq!(window.get_main_view(), MainView::Graphics);
    // The axial view through the beams' isocentre, the dose as a colour
    // wash over its isodose lines.
    let isocentre = ((test_corpus::HNC_ISOCENTRE[2] + 250.0) / 2.5).round() as i32;
    window.invoke_graphics_slice_moved(isocentre);
    window.invoke_graphics_dose_wash_toggled();
    shots.take(shown, "graphics", &[]);
    window.invoke_open_beams_eye();
    window.invoke_bev_drr_show(true);
    assert!(window.get_bev().drr_shown, "the DRR is drawn");
    shots.take(shown, "bev-drr", &[]);

    // View › Reference Graph with a second patient open (bug 1058): a
    // section per patient, the second without its structure set, so its
    // plan's missing target is drawn beside the plan.
    let second = TempDir::new("second");
    let files: Vec<_> = test_corpus::patient_session(
        21,
        &test_corpus::SessionSpec::SMALL,
        &test_corpus::SECOND_PATIENT,
    )
    .into_iter()
    .filter(|file| !file.name.contains("rtstruct"))
    .collect();
    test_corpus::write_files(files, &second.0).unwrap();
    session.open_paths(vec![second.0.clone()]);
    // The side panels collapsed, so the graph has the window's width.
    window.set_patient_collapsed(true);
    window.set_inspector_collapsed(true);
    window.invoke_show_reference_graph();
    slint::platform::update_timers_and_animations();
    assert!(window.get_graph_active());
    assert_eq!(window.get_graph_sections().row_count(), 2, "two patients");
    shots.take(shown, "reference-graph", &[]);

    // Every picture drawn is committed, and none is committed that is not
    // drawn: `tools/ifu` checks that each is linked from the IFU.
    let mut committed: Vec<String> = std::fs::read_dir(images_dir())
        .expect("docs/ifu/images")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    committed.sort();
    shots.drawn.sort();
    assert_eq!(
        committed, shots.drawn,
        "docs/ifu/images holds the pictures drawn"
    );
    assert!(
        session.workspace().files().len() > 100,
        "the patient is open"
    );
}
