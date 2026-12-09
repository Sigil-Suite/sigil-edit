// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Lays out the window the macOS disk image opens in: one window of
//! [`WINDOW_WIDTH`] × [`WINDOW_HEIGHT`] points, with no toolbar, sidebar,
//! path bar or status bar, in icon view with [`ICON_SIZE`]-point icons that
//! are neither sorted nor snapped to a grid, `Sigil Edit.app` on the left
//! and the Applications link on the right, over a background picture that
//! shows an arrow from one to the other and the words "Drag Sigil Edit to
//! Applications".
//!
//! [`stage`] writes what the layout needs into the folder the image is
//! built from, every item hidden from the window:
//!
//! - `.background/background.png` and `.background/background@2x.png`, the
//!   picture at 1× and 2×, rendered from its one source,
//!   `assets/dmg/background.svg`. On a Mac, `ci/macos/make-dmg.sh` joins
//!   them into [`BACKGROUND_FILE`], one TIFF holding both resolutions,
//!   which is how Finder shows a window's background sharp on a Retina
//!   screen and at its size on any other;
//! - `.DS_Store`, the window's view, written here rather than by Finder, so
//!   the build needs no one signed in and drives no Finder through
//!   AppleScript. Its background is an alias to
//!   `.background/background.tiff` on the volume [`VOLUME_NAME`].
//!
//! [`inspect`] reads a `.DS_Store` back, for the pipeline's check of the
//! image and for the tests.

mod alias;
pub mod background;
pub mod bplist;
pub mod ds_store;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bplist::Value;
use ds_store::{Data, Record};

/// The background's source, relative to the workspace root.
pub const SOURCE: &str = "assets/dmg/background.svg";

/// The font the background's words are set in, relative to the workspace
/// root: the one the app ships.
pub const FONT: &str = "crates/sigiledit/ui/fonts/IBMPlexSans-SemiBold.ttf";

/// The mounted volume's name, as `make-dmg.sh` gives it to `hdiutil`.
pub const VOLUME_NAME: &str = "Sigil Edit";

/// The app's name in the image.
pub const APP_NAME: &str = "Sigil Edit.app";

/// The link to /Applications in the image.
pub const APPLICATIONS_NAME: &str = "Applications";

/// The hidden folder holding the background.
pub const BACKGROUND_FOLDER: &str = ".background";

/// The background at 1× and at 2×, as rendered here.
pub const BACKGROUND_PNG: &str = "background.png";
/// See [`BACKGROUND_PNG`].
pub const BACKGROUND_PNG_2X: &str = "background@2x.png";

/// The background Finder shows: [`BACKGROUND_PNG`] and
/// [`BACKGROUND_PNG_2X`] in one TIFF, made on a Mac by `make-dmg.sh`.
pub const BACKGROUND_FILE: &str = "background.tiff";

/// The view's file.
pub const DS_STORE: &str = ".DS_Store";

/// The window's position on screen and its size, in points.
pub const WINDOW_X: u32 = 200;
/// See [`WINDOW_X`].
pub const WINDOW_Y: u32 = 120;
/// See [`WINDOW_X`]; the background's size too.
pub const WINDOW_WIDTH: u32 = 640;
/// See [`WINDOW_WIDTH`].
pub const WINDOW_HEIGHT: u32 = 400;

/// The icons' size, in points.
pub const ICON_SIZE: u32 = 128;

/// The icons' label size, in points.
pub const TEXT_SIZE: u32 = 14;

/// Where each icon's centre sits, in points from the window's top left:
/// the app on the left, the Applications link on the right, either side of
/// the background's arrow.
pub const POSITIONS: [(&str, u32, u32); 2] = [(APP_NAME, 160, 180), (APPLICATIONS_NAME, 480, 180)];

/// Why the layout could not be written or read.
#[derive(Debug)]
pub enum Error {
    /// A file could not be read.
    Read(PathBuf, io::Error),
    /// The font is not the one the words are set in.
    Font(PathBuf, String),
    /// The background could not be parsed, laid out or rendered.
    Background(PathBuf, String),
    /// The `.DS_Store` could not be written, or one read is not valid.
    DsStore(String),
    /// A file could not be written.
    Write(PathBuf, io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Read(path, e) => write!(f, "could not read {}: {e}", path.display()),
            Error::Font(path, e) => write!(f, "the font {}: {e}", path.display()),
            Error::Background(path, e) => {
                write!(f, "the background {}: {e}", path.display())
            }
            Error::DsStore(e) => write!(f, "the .DS_Store: {e}"),
            Error::Write(path, e) => write!(f, "could not write {}: {e}", path.display()),
        }
    }
}

impl std::error::Error for Error {}

/// The window's bounds as Finder writes them: `{{x, y}, {width, height}}`.
pub fn window_bounds() -> String {
    format!("{{{{{WINDOW_X}, {WINDOW_Y}}}, {{{WINDOW_WIDTH}, {WINDOW_HEIGHT}}}}}")
}

/// The window's settings (`bwsp`): its bounds, and no toolbar, sidebar,
/// path bar, status bar, tab bar or preview pane.
fn window_settings() -> Value {
    Value::Dict(vec![
        ("WindowBounds".into(), Value::String(window_bounds())),
        ("ShowToolbar".into(), Value::Bool(false)),
        ("ShowSidebar".into(), Value::Bool(false)),
        ("ContainerShowSidebar".into(), Value::Bool(false)),
        ("SidebarWidth".into(), Value::Int(0)),
        ("ShowPathbar".into(), Value::Bool(false)),
        ("ShowStatusBar".into(), Value::Bool(false)),
        ("ShowTabView".into(), Value::Bool(false)),
        ("PreviewPaneVisibility".into(), Value::Bool(false)),
    ])
}

/// The icon view's options (`icvp`): large icons, not arranged (so neither
/// sorted nor snapped to a grid), labels below, and the background picture.
fn icon_view_options() -> Result<Value, String> {
    let alias = alias::to_file(VOLUME_NAME, BACKGROUND_FOLDER, BACKGROUND_FILE)?;
    Ok(Value::Dict(vec![
        ("viewOptionsVersion".into(), Value::Int(1)),
        ("iconSize".into(), Value::Real(f64::from(ICON_SIZE))),
        ("textSize".into(), Value::Real(f64::from(TEXT_SIZE))),
        ("arrangeBy".into(), Value::String("none".into())),
        ("gridSpacing".into(), Value::Real(100.0)),
        ("gridOffsetX".into(), Value::Real(0.0)),
        ("gridOffsetY".into(), Value::Real(0.0)),
        ("labelOnBottom".into(), Value::Bool(true)),
        ("showItemInfo".into(), Value::Bool(false)),
        ("showIconPreview".into(), Value::Bool(true)),
        ("scrollPositionX".into(), Value::Real(0.0)),
        ("scrollPositionY".into(), Value::Real(0.0)),
        // 2: a picture, named by the alias.
        ("backgroundType".into(), Value::Int(2)),
        ("backgroundImageAlias".into(), Value::Data(alias)),
        ("backgroundColorRed".into(), Value::Real(1.0)),
        ("backgroundColorGreen".into(), Value::Real(1.0)),
        ("backgroundColorBlue".into(), Value::Real(1.0)),
    ]))
}

/// The `.DS_Store`'s records: the window's settings, icon view as the
/// view, its options, and each icon's position.
pub fn records() -> Result<Vec<Record>, String> {
    let mut records = vec![
        Record::new(".", b"vSrn", Data::Long(1)),
        Record::new(".", b"bwsp", ds_store::plist(&window_settings())?),
        Record::new(".", b"icvl", Data::Type(*b"icnv")),
        Record::new(".", b"icvp", ds_store::plist(&icon_view_options()?)?),
    ];
    for (name, x, y) in POSITIONS {
        records.push(Record::new(name, b"Iloc", ds_store::icon_location(x, y)));
    }
    Ok(records)
}

/// The `.DS_Store`'s bytes.
pub fn ds_store_bytes() -> Result<Vec<u8>, Error> {
    records()
        .and_then(|records| ds_store::write(&records))
        .map_err(Error::DsStore)
}

/// The files [`stage`] writes, relative to the staging folder, in order.
pub fn staged_files() -> [PathBuf; 3] {
    let background = Path::new(BACKGROUND_FOLDER);
    [
        background.join(BACKGROUND_PNG),
        background.join(BACKGROUND_PNG_2X),
        PathBuf::from(DS_STORE),
    ]
}

/// Writes the layout into `dir`, the folder the image is built from: the
/// background rendered from the SVG at `svg` with its words set in the font
/// at `font`, and the `.DS_Store`. Returns the files' paths.
pub fn stage(svg: &Path, font: &Path, dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let font_bytes = fs::read(font).map_err(|e| Error::Read(font.to_path_buf(), e))?;
    let db =
        background::font_database(font_bytes).map_err(|e| Error::Font(font.to_path_buf(), e))?;
    let svg_bytes = fs::read(svg).map_err(|e| Error::Read(svg.to_path_buf(), e))?;
    let bad = |e: String| Error::Background(svg.to_path_buf(), e);
    let tree = background::load(&svg_bytes, db).map_err(bad)?;
    let size = tree.size().to_int_size();
    if (size.width(), size.height()) != (WINDOW_WIDTH, WINDOW_HEIGHT) {
        return Err(bad(format!(
            "it is {} × {}, not the window's {WINDOW_WIDTH} × {WINDOW_HEIGHT}",
            size.width(),
            size.height()
        )));
    }
    let contents = [
        background::render_png(&tree, 1).map_err(bad)?,
        background::render_png(&tree, 2).map_err(bad)?,
        ds_store_bytes()?,
    ];

    let folder = dir.join(BACKGROUND_FOLDER);
    fs::create_dir_all(&folder).map_err(|e| Error::Write(folder.clone(), e))?;
    let mut written = Vec::new();
    for (name, bytes) in staged_files().iter().zip(contents) {
        let path = dir.join(name);
        fs::write(&path, bytes).map_err(|e| Error::Write(path.clone(), e))?;
        written.push(path);
    }
    Ok(written)
}

/// A `.DS_Store`'s view of a folder, as [`inspect`] reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The window's bounds, as Finder writes them.
    pub window_bounds: Option<String>,
    /// Whether each bar shows: the toolbar, the sidebar, the path bar and
    /// the status bar.
    pub bars: [(&'static str, Option<bool>); 4],
    /// The icons' size.
    pub icon_size: Option<f64>,
    /// How the icons are arranged: `none` is neither sorted nor snapped.
    pub arrange_by: Option<String>,
    /// The background picture's path within the volume, when the
    /// background is a picture.
    pub background: Option<String>,
    /// The volume the background's alias names.
    pub background_volume: Option<String>,
    /// Each icon's position, in the file's order.
    pub positions: Vec<(String, u32, u32)>,
}

/// Reads the view a `.DS_Store` gives its folder.
pub fn inspect(file: &[u8]) -> Result<Layout, Error> {
    let records = ds_store::read(file).map_err(Error::DsStore)?;
    let plist = |code: &[u8; 4]| -> Result<Option<Value>, Error> {
        match records.iter().find(|r| r.name == "." && &r.code == code) {
            Some(Record {
                data: Data::Blob(blob),
                ..
            }) => bplist::read(blob).map(Some).map_err(Error::DsStore),
            _ => Ok(None),
        }
    };
    let settings = plist(b"bwsp")?.unwrap_or(Value::Dict(Vec::new()));
    let options = plist(b"icvp")?.unwrap_or(Value::Dict(Vec::new()));
    let flag = |key: &str| match settings.get(key) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    let number = |key: &str| match options.get(key) {
        Some(Value::Real(x)) => Some(*x),
        Some(Value::Int(n)) => Some(*n as f64),
        _ => None,
    };
    let string = |value: Option<&Value>| match value {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let target = match (
        number("backgroundType"),
        options.get("backgroundImageAlias"),
    ) {
        // 2: a picture.
        (Some(2.0), Some(Value::Data(alias))) => Some(alias::read(alias).map_err(Error::DsStore)?),
        _ => None,
    };
    Ok(Layout {
        window_bounds: string(settings.get("WindowBounds")),
        bars: [
            ("toolbar", flag("ShowToolbar")),
            ("sidebar", flag("ShowSidebar")),
            ("pathbar", flag("ShowPathbar")),
            ("statusbar", flag("ShowStatusBar")),
        ],
        icon_size: number("iconSize"),
        arrange_by: string(options.get("arrangeBy")),
        background: target.as_ref().map(|t| t.path.clone()),
        background_volume: target.map(|t| t.volume),
        positions: records
            .iter()
            .filter(|r| &r.code == b"Iloc")
            .filter_map(|r| {
                ds_store::read_icon_location(&r.data).map(|(x, y)| (r.name.clone(), x, y))
            })
            .collect(),
    })
}

/// One line for each thing the layout gives, `-` where it gives none: the
/// form `ci/macos/smoke-bundle.sh` checks.
impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let or_dash = |value: Option<String>| value.unwrap_or_else(|| "-".into());
        writeln!(f, "window {}", or_dash(self.window_bounds.clone()))?;
        for (bar, shown) in &self.bars {
            writeln!(f, "{bar} {}", or_dash(shown.map(|b| b.to_string())))?;
        }
        writeln!(
            f,
            "icon-size {}",
            or_dash(self.icon_size.map(|s| s.to_string()))
        )?;
        writeln!(f, "arrange-by {}", or_dash(self.arrange_by.clone()))?;
        writeln!(f, "background {}", or_dash(self.background.clone()))?;
        writeln!(
            f,
            "background-volume {}",
            or_dash(self.background_volume.clone())
        )?;
        for (name, x, y) in &self.positions {
            writeln!(f, "position {name} {x} {y}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use resvg::tiny_skia::Pixmap;

    /// `relative`, a path in the workspace given with `/`, from this crate.
    fn workspace(relative: &str) -> PathBuf {
        relative.split('/').fold(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".."),
            |path, part| path.join(part),
        )
    }

    /// A new, empty folder for one test, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "sigiledit-dmg-layout-{test}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn tree() -> resvg::usvg::Tree {
        let font = fs::read(workspace(FONT)).unwrap();
        let svg = fs::read(workspace(SOURCE)).unwrap();
        background::load(&svg, background::font_database(font).unwrap()).unwrap()
    }

    /// The relative luminance of an sRGB colour, as WCAG defines it.
    fn luminance([r, g, b]: [u8; 3]) -> f64 {
        let linear = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    /// The WCAG contrast ratio of two colours.
    fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn rgb(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 3] {
        let p = pixmap.pixel(x, y).unwrap().demultiply();
        [p.red(), p.green(), p.blue()]
    }

    /// The fill: the colour of the window's top left corner.
    fn fill(pixmap: &Pixmap) -> [u8; 3] {
        rgb(pixmap, 2, 2)
    }

    /// Whether any pixel in the rectangle, given in points at `scale`,
    /// differs from the fill.
    fn drawn_in(pixmap: &Pixmap, scale: u32, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> bool {
        let fill = fill(pixmap);
        (y0 * scale..y1 * scale)
            .any(|y| (x0 * scale..x1 * scale).any(|x| rgb(pixmap, x, y) != fill))
    }

    /// The text's band and the arrow's, in points.
    const WORDS: (u32, u32, u32, u32) = (100, 310, 540, 345);
    const ARROW: (u32, u32, u32, u32) = (250, 150, 390, 210);

    #[test]
    fn the_font_is_the_one_the_app_ships_and_names_its_family() {
        let font = workspace(FONT);
        let in_app = workspace("crates/sigiledit/ui/fonts").join("IBMPlexSans-SemiBold.ttf");
        assert_eq!(font, in_app);
        let db = background::font_database(fs::read(&font).unwrap()).unwrap();
        let face = db.faces().next().unwrap();
        assert_eq!(face.weight.0, 600, "SemiBold");
        assert_eq!(db.faces().count(), 1, "no other font is loaded");
    }

    #[test]
    fn another_font_is_refused() {
        let mono = workspace("crates/sigiledit/ui/fonts/IBMPlexMono-SemiBold.ttf");
        assert!(background::font_database(fs::read(mono).unwrap()).is_err());
        assert!(background::font_database(b"not a font".to_vec()).is_err());
    }

    #[test]
    fn words_without_their_font_are_an_error() {
        let svg = fs::read(workspace(SOURCE)).unwrap();
        let error = background::load(&svg, resvg::usvg::fontdb::Database::new()).unwrap_err();
        assert!(error.contains("could not be set"), "{error}");
        let no_text = br#"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="400"/>"#;
        let font = fs::read(workspace(FONT)).unwrap();
        let db = background::font_database(font).unwrap();
        assert!(
            background::load(no_text, db).is_err(),
            "the words are needed"
        );
    }

    #[test]
    fn renders_at_1x_and_2x() {
        let tree = tree();
        for scale in [1, 2] {
            let pixmap = background::render(&tree, scale).unwrap();
            assert_eq!(
                (pixmap.width(), pixmap.height()),
                (WINDOW_WIDTH * scale, WINDOW_HEIGHT * scale)
            );
            assert_eq!(pixmap.pixel(1, 1).unwrap().alpha(), 255, "opaque");
        }
    }

    #[test]
    fn the_words_and_the_arrow_are_drawn_at_each_scale() {
        let tree = tree();
        for scale in [1, 2] {
            let pixmap = background::render(&tree, scale).unwrap();
            assert!(drawn_in(&pixmap, scale, WORDS), "the words at {scale}×");
            assert!(drawn_in(&pixmap, scale, ARROW), "the arrow at {scale}×");
            // Nothing is drawn under the icons, so they stand on the fill.
            for (name, x, y) in POSITIONS {
                let icon = (x - 40, y - 40, x + 40, y + 40);
                assert!(!drawn_in(&pixmap, scale, icon), "under {name} at {scale}×");
            }
        }
    }

    #[test]
    fn the_arrow_runs_from_the_app_to_applications() {
        let pixmap = background::render(&tree(), 1).unwrap();
        let [(_, app_x, y), (_, applications_x, _)] = POSITIONS;
        let half = ICON_SIZE / 2;
        assert!(drawn_in(
            &pixmap,
            1,
            (app_x + half, y - 4, app_x + half + 40, y + 4)
        ));
        assert!(drawn_in(
            &pixmap,
            1,
            (
                applications_x - half - 40,
                y - 4,
                applications_x - half,
                y + 4
            )
        ));
        // The head points right: it is drawn above and below the shaft at
        // its right end, not at its left.
        assert!(drawn_in(&pixmap, 1, (360, 160, 380, 170)));
        assert!(!drawn_in(&pixmap, 1, (256, 160, 276, 170)));
    }

    #[test]
    fn reads_in_light_and_dark_finder() {
        let pixmap = background::render(&tree(), 1).unwrap();
        let fill = fill(&pixmap);
        let [r, g, b] = fill;
        assert!(r > g && b > g, "purple: {fill:?}");
        // Finder labels the icons in black in light mode and in white in
        // dark mode; the fill sits between, with WCAG AA contrast to both.
        assert!(contrast(fill, [0, 0, 0]) >= 4.5, "black labels on {fill:?}");
        assert!(
            contrast(fill, [255, 255, 255]) >= 4.5,
            "white labels on {fill:?}"
        );
        // The words are white, with the same contrast to the fill.
        let words = (WORDS.1..WORDS.3)
            .flat_map(|y| (WORDS.0..WORDS.2).map(move |x| (x, y)))
            .map(|(x, y)| rgb(&pixmap, x, y))
            .max_by(|a, b| luminance(*a).total_cmp(&luminance(*b)))
            .unwrap();
        assert_eq!(words, [255, 255, 255]);
    }

    #[test]
    fn stages_the_background_and_the_ds_store() {
        let dir = TempDir::new("stage");
        let written = stage(&workspace(SOURCE), &workspace(FONT), &dir.0).unwrap();
        let expected: Vec<_> = staged_files().iter().map(|f| dir.0.join(f)).collect();
        assert_eq!(written, expected);

        let png_size = |path: &Path| {
            let pixmap = Pixmap::decode_png(&fs::read(path).unwrap()).unwrap();
            (pixmap.width(), pixmap.height())
        };
        assert_eq!(png_size(&written[0]), (640, 400));
        assert_eq!(png_size(&written[1]), (1280, 800));
        let layout = inspect(&fs::read(&written[2]).unwrap()).unwrap();
        assert_eq!(
            layout.background.as_deref(),
            Some(".background/background.tiff")
        );

        // Everything staged is hidden: a dot file, or in a dot folder.
        let mut names: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, [".DS_Store", ".background"]);
        assert!(names.iter().all(|n| n.starts_with('.')));
    }

    #[test]
    fn staging_fails_without_the_font_and_writes_nothing() {
        let dir = TempDir::new("no-font");
        let missing = dir.0.join("missing.ttf");
        let error = stage(&workspace(SOURCE), &missing, &dir.0).unwrap_err();
        assert!(matches!(&error, Error::Read(path, _) if path == &missing));
        assert!(!dir.0.exists());
    }

    #[test]
    fn staging_refuses_a_background_of_another_size() {
        let dir = TempDir::new("size");
        fs::create_dir_all(&dir.0).unwrap();
        let svg = dir.0.join("small.svg");
        fs::write(
            &svg,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="200"><text x="10" y="20" font-family="IBM Plex Sans">Hi</text></svg>"#,
        )
        .unwrap();
        let error = stage(&svg, &workspace(FONT), &dir.0).unwrap_err();
        assert!(
            error.to_string().contains("not the window's 640 × 400"),
            "{error}"
        );
        assert!(!dir.0.join(DS_STORE).exists());
    }

    #[test]
    fn the_ds_store_round_trips_the_layout() {
        let layout = inspect(&ds_store_bytes().unwrap()).unwrap();
        assert_eq!(
            layout,
            Layout {
                window_bounds: Some("{{200, 120}, {640, 400}}".into()),
                bars: [
                    ("toolbar", Some(false)),
                    ("sidebar", Some(false)),
                    ("pathbar", Some(false)),
                    ("statusbar", Some(false)),
                ],
                icon_size: Some(128.0),
                arrange_by: Some("none".into()),
                background: Some(".background/background.tiff".into()),
                background_volume: Some("Sigil Edit".into()),
                positions: vec![
                    ("Applications".into(), 480, 180),
                    ("Sigil Edit.app".into(), 160, 180),
                ],
            }
        );
    }

    #[test]
    fn the_app_is_left_of_applications_on_one_line_inside_the_window() {
        let [(app, app_x, app_y), (link, link_x, link_y)] = POSITIONS;
        assert_eq!((app, link), ("Sigil Edit.app", "Applications"));
        assert!(app_x < link_x);
        assert_eq!(app_y, link_y);
        let half = ICON_SIZE / 2;
        for (x, y) in [(app_x, app_y), (link_x, link_y)] {
            assert!(x >= half && x + half <= WINDOW_WIDTH);
            assert!(y >= half && y + half <= WINDOW_HEIGHT);
        }
        assert!(app_x + half < link_x - half, "the icons do not overlap");
    }

    #[test]
    fn the_view_is_icons_with_no_bars_and_a_picture() {
        let records = records().unwrap();
        let get = |code: &[u8; 4]| {
            records
                .iter()
                .find(|r| r.name == "." && &r.code == code)
                .map(|r| r.data.clone())
        };
        assert_eq!(get(b"icvl"), Some(Data::Type(*b"icnv")), "icon view");
        let Some(Data::Blob(icvp)) = get(b"icvp") else {
            panic!("icon view options")
        };
        let options = bplist::read(&icvp).unwrap();
        assert_eq!(options.get("backgroundType"), Some(&Value::Int(2)));
        assert_eq!(
            options.get("arrangeBy"),
            Some(&Value::String("none".into()))
        );
        let Some(Data::Blob(bwsp)) = get(b"bwsp") else {
            panic!("window settings")
        };
        let settings = bplist::read(&bwsp).unwrap();
        for bar in [
            "ShowToolbar",
            "ShowSidebar",
            "ShowPathbar",
            "ShowStatusBar",
            "ShowTabView",
        ] {
            assert_eq!(settings.get(bar), Some(&Value::Bool(false)), "{bar}");
        }
    }

    #[test]
    fn prints_one_line_for_each_setting() {
        let layout = inspect(&ds_store_bytes().unwrap()).unwrap();
        assert_eq!(
            layout.to_string(),
            "window {{200, 120}, {640, 400}}\n\
             toolbar false\n\
             sidebar false\n\
             pathbar false\n\
             statusbar false\n\
             icon-size 128\n\
             arrange-by none\n\
             background .background/background.tiff\n\
             background-volume Sigil Edit\n\
             position Applications 480 180\n\
             position Sigil Edit.app 160 180\n"
        );
    }

    #[test]
    fn an_empty_ds_store_prints_dashes() {
        let empty = ds_store::write(&[]).unwrap();
        let text = inspect(&empty).unwrap().to_string();
        assert!(text.contains("background -\n"));
        assert!(!text.contains("position"));
    }
}
