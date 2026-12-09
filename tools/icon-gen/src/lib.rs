// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Generates SigilEdit's icon files from the one source,
//! `assets/icon/sigiledit-icon.svg`.
//!
//! Every size is rasterized from the vector at that size, never scaled from
//! another bitmap. Each output has its own function: the Windows `.ico`, the
//! macOS `.icns`, the PNG the app shows, and the web build's favicon and web
//! app icons. The app's build script calls [`generate`]; the `icon-gen`
//! binary runs it by hand or in the pipeline, and `icon-gen web` runs
//! [`generate_web`] when the web build is packaged.
//!
//! A file is written only when its bytes change, so a build script that
//! regenerates the icons does not make Cargo or Slint rebuild what embeds
//! them.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use image::ExtendedColorType;
use image::codecs::ico::{IcoEncoder, IcoFrame};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

/// The icon's source, relative to the workspace root.
pub const SOURCE: &str = "assets/icon/sigiledit-icon.svg";

/// The sizes in the Windows `.ico`, in pixels.
pub const ICO_SIZES: [u32; 6] = [16, 24, 32, 48, 64, 256];

/// The Windows icon: the installer, its shortcut, Apps and features, and the
/// executable's resource icon.
pub const ICO_FILE: &str = "sigiledit.ico";

/// The entries in the macOS `.icns`: each one's ICNS type and its size in
/// pixels. Every entry holds a PNG, the format macOS has read for every type
/// here since 10.7. `ic10` is the 1024 px image (512 pt at 2×).
pub const ICNS_ENTRIES: [([u8; 4], u32); 7] = [
    (*b"icp4", 16),
    (*b"icp5", 32),
    (*b"icp6", 64),
    (*b"ic07", 128),
    (*b"ic08", 256),
    (*b"ic09", 512),
    (*b"ic10", 1024),
];

/// The macOS icon: the app bundle's icon, which Finder, the Dock and the app
/// switcher show.
pub const ICNS_FILE: &str = "sigiledit.icns";

/// The size of the app's own icon, in pixels.
pub const PNG_SIZE: u32 = 256;

/// The app's own icon: the window's icon (title bar and taskbar) and the
/// mark in the First launch dialog and the About box.
pub const PNG_FILE: &str = "sigiledit-256.png";

/// The sizes in the web build's favicon, in pixels.
pub const FAVICON_SIZES: [u32; 3] = [16, 32, 48];

/// The web build's favicon, for browsers that ask for `/favicon.ico`.
pub const FAVICON_FILE: &str = "favicon.ico";

/// The web build's PNG favicons and web app icons: each file and its size
/// in pixels. The 32 px PNG is the favicon `index.html` names; the 180 px
/// one is the icon iOS and iPadOS put on the home screen; the 192 and
/// 512 px ones are the web app's icons, named in [`MANIFEST_FILE`].
pub const WEB_PNGS: [(&str, u32); 4] = [
    ("favicon-32.png", 32),
    ("apple-touch-icon.png", 180),
    ("icon-192.png", 192),
    ("icon-512.png", 512),
];

/// The web app manifest, which names the web app's icons.
pub const MANIFEST_FILE: &str = "site.webmanifest";

/// The icon's colour, the web app's theme colour.
pub const THEME_COLOR: &str = "#800080";

/// Why the icons could not be generated.
#[derive(Debug)]
pub enum Error {
    /// The SVG could not be read.
    Read(PathBuf, io::Error),
    /// The SVG could not be parsed.
    Parse(PathBuf, String),
    /// The SVG could not be rasterized at this size.
    Render(u32),
    /// A rendered size could not be encoded.
    Encode(String),
    /// An output could not be written.
    Write(PathBuf, io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Read(path, e) => write!(f, "could not read the icon {}: {e}", path.display()),
            Error::Parse(path, e) => {
                write!(f, "the icon {} is not a valid SVG: {e}", path.display())
            }
            Error::Render(size) => write!(f, "could not render the icon at {size} px"),
            Error::Encode(e) => write!(f, "could not encode the icon: {e}"),
            Error::Write(path, e) => write!(f, "could not write {}: {e}", path.display()),
        }
    }
}

impl std::error::Error for Error {}

/// Reads and parses the SVG at `path`.
pub fn load(path: &Path) -> Result<Tree, Error> {
    let data = fs::read(path).map_err(|e| Error::Read(path.to_path_buf(), e))?;
    Tree::from_data(&data, &Options::default())
        .map_err(|e| Error::Parse(path.to_path_buf(), e.to_string()))
}

/// Rasterizes `tree` to a `size` × `size` pixmap, scaled from the vector.
pub fn render(tree: &Tree, size: u32) -> Result<Pixmap, Error> {
    let mut pixmap = Pixmap::new(size, size).ok_or(Error::Render(size))?;
    let view = tree.size();
    let transform = Transform::from_scale(size as f32 / view.width(), size as f32 / view.height());
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}

/// `tree` rasterized at `size` and encoded as a PNG.
pub fn render_png(tree: &Tree, size: u32) -> Result<Vec<u8>, Error> {
    render(tree, size)?
        .encode_png()
        .map_err(|e| Error::Encode(e.to_string()))
}

/// The `.ico` of `tree`: one PNG-encoded entry for each of [`ICO_SIZES`].
pub fn ico_bytes(tree: &Tree) -> Result<Vec<u8>, Error> {
    ico_bytes_of(tree, &ICO_SIZES)
}

/// An `.ico` of `tree`: one PNG-encoded entry for each of `sizes`.
fn ico_bytes_of(tree: &Tree, sizes: &[u32]) -> Result<Vec<u8>, Error> {
    let frames = sizes
        .iter()
        .map(|&size| {
            let png = render_png(tree, size)?;
            IcoFrame::with_encoded(png, size, size, ExtendedColorType::Rgba8)
                .map_err(|e| Error::Encode(e.to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut bytes = Vec::new();
    IcoEncoder::new(&mut bytes)
        .encode_images(&frames)
        .map_err(|e| Error::Encode(e.to_string()))?;
    Ok(bytes)
}

/// The `.icns` of `tree`: one PNG-encoded entry for each of
/// [`ICNS_ENTRIES`].
///
/// The container is simple enough to write here: the magic `icns` and the
/// whole file's length, then for each entry its type, its length (with its
/// own 8-byte header) and its data. Lengths are big-endian.
pub fn icns_bytes(tree: &Tree) -> Result<Vec<u8>, Error> {
    let mut entries = Vec::new();
    for (kind, size) in ICNS_ENTRIES {
        let png = render_png(tree, size)?;
        entries.extend_from_slice(&kind);
        entries.extend_from_slice(&icns_length(8 + png.len())?);
        entries.extend_from_slice(&png);
    }
    let mut bytes = Vec::with_capacity(8 + entries.len());
    bytes.extend_from_slice(b"icns");
    bytes.extend_from_slice(&icns_length(8 + entries.len())?);
    bytes.extend_from_slice(&entries);
    Ok(bytes)
}

/// `len` as an ICNS length field: four big-endian bytes.
fn icns_length(len: usize) -> Result<[u8; 4], Error> {
    u32::try_from(len)
        .map(u32::to_be_bytes)
        .map_err(|_| Error::Encode(format!("an .icns of {len} bytes is too large")))
}

/// Writes [`ICO_FILE`] into `dir`, and returns its path.
pub fn write_ico(tree: &Tree, dir: &Path) -> Result<PathBuf, Error> {
    write_if_changed(&dir.join(ICO_FILE), &ico_bytes(tree)?)
}

/// Writes [`ICNS_FILE`] into `dir`, and returns its path.
pub fn write_icns(tree: &Tree, dir: &Path) -> Result<PathBuf, Error> {
    write_if_changed(&dir.join(ICNS_FILE), &icns_bytes(tree)?)
}

/// Writes [`PNG_FILE`], [`PNG_SIZE`] px square, into `dir`, and returns its
/// path.
pub fn write_png(tree: &Tree, dir: &Path) -> Result<PathBuf, Error> {
    write_if_changed(&dir.join(PNG_FILE), &render_png(tree, PNG_SIZE)?)
}

/// Generates every icon file from the SVG at `svg` into `dir`, creating
/// `dir` if needed, and returns their paths.
pub fn generate(svg: &Path, dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let tree = load(svg)?;
    fs::create_dir_all(dir).map_err(|e| Error::Write(dir.to_path_buf(), e))?;
    Ok(vec![
        write_ico(&tree, dir)?,
        write_png(&tree, dir)?,
        write_icns(&tree, dir)?,
    ])
}

/// The web app manifest: the app's name, standalone display, the theme
/// colour, and the 192 and 512 px icons of [`WEB_PNGS`].
pub fn manifest() -> String {
    let icons: Vec<String> = WEB_PNGS
        .iter()
        .filter(|(name, _)| name.starts_with("icon-"))
        .map(|(name, size)| {
            format!(
                "    {{ \"src\": \"{name}\", \"sizes\": \"{size}x{size}\", \"type\": \"image/png\" }}"
            )
        })
        .collect();
    format!(
        "{{\n  \"name\": \"Sigil Edit\",\n  \"short_name\": \"Sigil Edit\",\n  \
         \"start_url\": \".\",\n  \"display\": \"standalone\",\n  \
         \"background_color\": \"{THEME_COLOR}\",\n  \"theme_color\": \"{THEME_COLOR}\",\n  \
         \"icons\": [\n{}\n  ]\n}}\n",
        icons.join(",\n")
    )
}

/// Writes the web build's icons into `dir`: [`FAVICON_FILE`] (each of
/// [`FAVICON_SIZES`]), each of [`WEB_PNGS`] and [`MANIFEST_FILE`]. Returns
/// their paths.
pub fn write_web_icons(tree: &Tree, dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut written = vec![write_if_changed(
        &dir.join(FAVICON_FILE),
        &ico_bytes_of(tree, &FAVICON_SIZES)?,
    )?];
    for (name, size) in WEB_PNGS {
        written.push(write_if_changed(&dir.join(name), &render_png(tree, size)?)?);
    }
    written.push(write_if_changed(
        &dir.join(MANIFEST_FILE),
        manifest().as_bytes(),
    )?);
    Ok(written)
}

/// Generates the web build's icons from the SVG at `svg` into `dir`,
/// creating `dir` if needed, and returns their paths.
pub fn generate_web(svg: &Path, dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let tree = load(svg)?;
    fs::create_dir_all(dir).map_err(|e| Error::Write(dir.to_path_buf(), e))?;
    write_web_icons(&tree, dir)
}

/// Writes `bytes` to `path` unless it already holds them, and returns
/// `path`.
fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<PathBuf, Error> {
    if fs::read(path).ok().as_deref() != Some(bytes) {
        fs::write(path, bytes).map_err(|e| Error::Write(path.to_path_buf(), e))?;
    }
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The committed source.
    fn source() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(SOURCE)
    }

    /// A new, empty folder for one test, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("sigiledit-icon-gen-{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The width and height of a PNG, from its header.
    fn png_size(png: &[u8]) -> (u32, u32) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "a PNG");
        let be = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        (be(16), be(20))
    }

    /// The `.ico` directory: each entry's size as the directory gives it,
    /// and as its PNG's own header gives it.
    fn ico_entries(ico: &[u8]) -> Vec<((u32, u32), (u32, u32))> {
        let le16 = |at: usize| u16::from_le_bytes(ico[at..at + 2].try_into().unwrap());
        let le32 = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((le16(0), le16(2)), (0, 1), "an icon resource");
        // A width or height byte of 0 means 256.
        let px = |byte: u8| if byte == 0 { 256 } else { u32::from(byte) };
        (0..usize::from(le16(4)))
            .map(|i| {
                let entry = 6 + 16 * i;
                let (len, offset) = (le32(entry + 8), le32(entry + 12));
                (
                    (px(ico[entry]), px(ico[entry + 1])),
                    png_size(&ico[offset..offset + len]),
                )
            })
            .collect()
    }

    /// The `.icns` entries: each one's type, and the size its PNG's own
    /// header gives. Checks the container's lengths on the way.
    fn icns_entries(icns: &[u8]) -> Vec<([u8; 4], (u32, u32))> {
        let be = |at: usize| u32::from_be_bytes(icns[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(&icns[..4], b"icns", "an .icns");
        assert_eq!(be(4), icns.len(), "the file's length");
        let mut entries = Vec::new();
        let mut at = 8;
        while at < icns.len() {
            let kind: [u8; 4] = icns[at..at + 4].try_into().unwrap();
            let len = be(at + 4);
            assert!(len > 8 && at + len <= icns.len(), "the entry's length");
            entries.push((kind, png_size(&icns[at + 8..at + len])));
            at += len;
        }
        assert_eq!(at, icns.len(), "the entries fill the file");
        entries
    }

    #[test]
    fn generates_every_file() {
        let dir = TempDir::new("every-file");
        let written = generate(&source(), &dir.0).unwrap();
        assert_eq!(
            written,
            vec![
                dir.0.join(ICO_FILE),
                dir.0.join(PNG_FILE),
                dir.0.join(ICNS_FILE)
            ]
        );
        for path in &written {
            assert!(path.is_file(), "{} exists", path.display());
        }
    }

    #[test]
    fn the_ico_holds_each_size() {
        let dir = TempDir::new("ico-sizes");
        generate(&source(), &dir.0).unwrap();
        let ico = fs::read(dir.0.join(ICO_FILE)).unwrap();
        let expected: Vec<_> = ICO_SIZES.iter().map(|&s| ((s, s), (s, s))).collect();
        assert_eq!(ico_entries(&ico), expected);
    }

    #[test]
    fn the_icns_holds_each_size() {
        let dir = TempDir::new("icns-sizes");
        generate(&source(), &dir.0).unwrap();
        let icns = fs::read(dir.0.join(ICNS_FILE)).unwrap();
        let expected: Vec<_> = ICNS_ENTRIES
            .iter()
            .map(|&(kind, size)| (kind, (size, size)))
            .collect();
        assert_eq!(icns_entries(&icns), expected);
    }

    #[test]
    fn generates_every_web_file_at_each_size() {
        let dir = TempDir::new("web");
        let written = generate_web(&source(), &dir.0).unwrap();
        let mut expected = vec![dir.0.join(FAVICON_FILE)];
        expected.extend(WEB_PNGS.iter().map(|(name, _)| dir.0.join(name)));
        expected.push(dir.0.join(MANIFEST_FILE));
        assert_eq!(written, expected);
        for path in &written {
            assert!(path.is_file(), "{} exists", path.display());
        }

        let favicon = fs::read(dir.0.join(FAVICON_FILE)).unwrap();
        let sizes: Vec<_> = FAVICON_SIZES.iter().map(|&s| ((s, s), (s, s))).collect();
        assert_eq!(ico_entries(&favicon), sizes);
        for (name, size) in WEB_PNGS {
            let png = fs::read(dir.0.join(name)).unwrap();
            assert_eq!(png_size(&png), (size, size), "{name}");
        }
        assert_eq!(
            WEB_PNGS.map(|(_, size)| size),
            [32, 180, 192, 512],
            "the favicon, the home-screen icon and the web app's icons"
        );
    }

    #[test]
    fn the_manifest_names_the_web_app_icons_and_the_theme_colour() {
        let manifest = manifest();
        assert!(manifest.contains("\"display\": \"standalone\""));
        assert!(manifest.contains("\"theme_color\": \"#800080\""));
        assert!(manifest.contains(
            "{ \"src\": \"icon-192.png\", \"sizes\": \"192x192\", \"type\": \"image/png\" }"
        ));
        assert!(manifest.contains(
            "{ \"src\": \"icon-512.png\", \"sizes\": \"512x512\", \"type\": \"image/png\" }"
        ));
        assert!(!manifest.contains("apple-touch-icon"));
    }

    #[test]
    fn the_icns_has_the_types_macos_reads_for_each_size() {
        let types: Vec<_> = ICNS_ENTRIES
            .iter()
            .map(|(kind, size)| (std::str::from_utf8(kind).unwrap(), *size))
            .collect();
        assert_eq!(
            types,
            [
                ("icp4", 16),
                ("icp5", 32),
                ("icp6", 64),
                ("ic07", 128),
                ("ic08", 256),
                ("ic09", 512),
                ("ic10", 1024)
            ]
        );
    }

    #[test]
    fn the_png_is_256_px_with_the_mark_on_a_clear_corner() {
        let dir = TempDir::new("png");
        generate(&source(), &dir.0).unwrap();
        let png = fs::read(dir.0.join(PNG_FILE)).unwrap();
        assert_eq!(png_size(&png), (PNG_SIZE, PNG_SIZE));

        let pixmap = Pixmap::decode_png(&png).unwrap();
        let alpha = |x, y| pixmap.pixel(x, y).unwrap().alpha();
        assert_eq!(
            alpha(PNG_SIZE / 2, PNG_SIZE / 2),
            255,
            "the centre is drawn"
        );
        assert_eq!(alpha(0, 0), 0, "the corner is clear");
    }

    #[test]
    fn each_size_is_rendered_from_the_vector() {
        let tree = load(&source()).unwrap();
        for size in ICO_SIZES {
            let pixmap = render(&tree, size).unwrap();
            assert_eq!((pixmap.width(), pixmap.height()), (size, size));
            let centre = pixmap.pixel(size / 2, size / 2).unwrap();
            assert_eq!(centre.alpha(), 255, "{size} px is drawn");
        }
    }

    #[test]
    fn an_unchanged_file_is_not_rewritten() {
        let dir = TempDir::new("unchanged");
        let png = generate(&source(), &dir.0).unwrap().remove(1);
        let before = fs::metadata(&png).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        generate(&source(), &dir.0).unwrap();
        assert_eq!(fs::metadata(&png).unwrap().modified().unwrap(), before);
    }

    #[test]
    fn a_missing_svg_is_a_read_error() {
        let dir = TempDir::new("missing");
        let missing = dir.0.join("missing.svg");
        let error = generate(&missing, &dir.0).unwrap_err();
        assert!(matches!(&error, Error::Read(path, _) if path == &missing));
        assert!(error.to_string().starts_with("could not read the icon"));
        assert!(!dir.0.exists(), "nothing is written");
    }

    #[test]
    fn an_invalid_svg_is_a_parse_error() {
        let dir = TempDir::new("invalid");
        fs::create_dir_all(&dir.0).unwrap();
        let bad = dir.0.join("bad.svg");
        fs::write(&bad, "not an svg").unwrap();
        let error = generate(&bad, &dir.0).unwrap_err();
        assert!(matches!(&error, Error::Parse(path, _) if path == &bad));
        assert!(error.to_string().contains("is not a valid SVG"));
        assert!(!dir.0.join(ICO_FILE).exists());
        assert!(!dir.0.join(ICNS_FILE).exists());
    }
}
