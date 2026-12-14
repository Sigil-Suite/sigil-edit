// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! SigilEdit's Instructions for Use (IFU), built from the Markdown sources in
//! `docs/ifu/`: one file per section, in the order `docs/ifu/order.txt`
//! gives, with the screenshots in `docs/ifu/images/`.
//!
//! Some parts are generated from the code, never written by hand, so they
//! cannot drift from the app ([`markers`]): the version, the menus and
//! shortcuts, the "Not for clinical use" statement, the DICOM objects and
//! the known limitations are written into the sources by `ifu update` and
//! checked by `ifu check` and this crate's tests ([`check`], with the
//! `generate` feature). The build and its date are stamped only when the IFU
//! is rendered ([`Stamp`]).
//!
//! The IFU is rendered as one self-contained HTML file ([`html`]): its
//! images inline, its styles in the file, nothing loaded from a network,
//! for reading on screen in light and dark and for printing. It is also
//! written as the input for the PDF ([`typst`]), which the release pipeline
//! compiles with a pinned Typst; `cargo` never calls Typst.

use std::path::{Path, PathBuf};

pub mod html;
pub mod markers;
pub mod typst;

#[cfg(feature = "generate")]
pub mod check;
#[cfg(feature = "generate")]
pub mod generate;

use markers::Marker;

/// The folder of the IFU's sources, relative to the repository root.
pub const DOCS_DIR: &str = "docs/ifu";

/// The file in [`DOCS_DIR`] that lists the sections' files in order.
pub const ORDER_FILE: &str = "order.txt";

/// The folder in [`DOCS_DIR`] that holds the screenshots.
pub const IMAGES_DIR: &str = "images";

/// The size every screenshot is drawn at, in pixels.
pub const SHOT_SIZE: (u32, u32) = (1440, 900);

/// The Markdown extensions the sources may use: tables, strikethrough and
/// the GFM block quotes that mark a warning or a note.
pub fn markdown_options() -> pulldown_cmark::Options {
    pulldown_cmark::Options::ENABLE_TABLES
        | pulldown_cmark::Options::ENABLE_STRIKETHROUGH
        | pulldown_cmark::Options::ENABLE_GFM
}

/// One section's source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Its file name, as the order file lists it.
    pub name: String,
    /// Its text, with LF line endings.
    pub text: String,
}

/// The IFU's sources: every section, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Docs {
    /// The folder they were read from.
    pub dir: PathBuf,
    /// The sections, in the order file's order.
    pub sections: Vec<Source>,
}

/// The file names the order file `text` lists, in order: one per line,
/// blank lines and lines starting with `#` left out.
pub fn read_order(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// `text` with CRLF line endings made LF, so a checkout with either
/// compares alike.
pub fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

impl Docs {
    /// Reads the sources in `dir`, in the order its order file gives.
    pub fn load(dir: &Path) -> Result<Docs, String> {
        let order_path = dir.join(ORDER_FILE);
        let order = std::fs::read_to_string(&order_path)
            .map_err(|e| format!("{}: {e}", order_path.display()))?;
        let mut sections = Vec::new();
        for name in read_order(&order) {
            let path = dir.join(&name);
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            sections.push(Source {
                name,
                text: lf(&text),
            });
        }
        if sections.is_empty() {
            return Err(format!("{} lists no section", order_path.display()));
        }
        Ok(Docs {
            dir: dir.to_path_buf(),
            sections,
        })
    }

    /// Each section as the reader sees it: every generated part's tags
    /// dropped, and the stamped parts filled in from `stamp`.
    pub fn reader_sources(&self, stamp: &Stamp) -> Result<Vec<Source>, String> {
        self.sections
            .iter()
            .map(|source| {
                let parts = markers::parse(&source.text).map_err(|errors| {
                    let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
                    format!("{}: {}", source.name, errors.join("; "))
                })?;
                Ok(Source {
                    name: source.name.clone(),
                    text: markers::strip(&source.text, &parts, |marker| match marker {
                        Marker::Build => Some(stamp.build.clone()),
                        Marker::Date => Some(stamp.date.clone()),
                        _ => None,
                    }),
                })
            })
            .collect()
    }

    /// The IFU's version, as its first `version` part gives it.
    pub fn version(&self) -> Option<String> {
        self.sections.iter().find_map(|source| {
            let parts = markers::parse(&source.text).ok()?;
            parts
                .iter()
                .find(|part| part.marker == Marker::Version)
                .map(|part| source.text[part.body.clone()].trim().to_owned())
        })
    }
}

/// What the rendered IFU is stamped with: the build it describes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    /// The build: the commit, such as `f6e5599f1a2b`.
    pub build: String,
    /// The commit's date, such as `2026-12-13`.
    pub date: String,
}

/// The environment variable that names the build, where there is no git.
pub const BUILD_VAR: &str = "SIGILEDIT_BUILD";
/// The environment variable that gives the build's date.
pub const DATE_VAR: &str = "SIGILEDIT_BUILD_DATE";

impl Stamp {
    /// The stamp of the checkout at `root`: [`BUILD_VAR`] and [`DATE_VAR`]
    /// when set, else the commit git has checked out and its date, else
    /// `unknown`.
    pub fn of_checkout(root: &Path) -> Stamp {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(root)
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        Stamp {
            build: var(BUILD_VAR)
                .map(|build| build.chars().take(12).collect())
                .or_else(|| git(&["rev-parse", "--short=12", "HEAD"]))
                .unwrap_or_else(|| "unknown".to_owned()),
            date: var(DATE_VAR)
                .or_else(|| git(&["log", "-1", "--format=%cs"]))
                .unwrap_or_else(|| "unknown".to_owned()),
        }
    }
}

/// One heading of the IFU, as the table of contents lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// Its level in the source: 1 for a section's title.
    pub level: u8,
    /// Its number, such as `3` or `3.2`; empty on the title page.
    pub number: String,
    /// Its text.
    pub text: String,
    /// The id it is linked by, unique in the IFU.
    pub slug: String,
}

/// The id for a heading `text`: lower case letters and digits, joined by
/// `-`.
pub fn slug(text: &str) -> String {
    let mut slug = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-').to_owned();
    if slug.is_empty() {
        "section".to_owned()
    } else {
        slug
    }
}

/// Every heading of `sources`, numbered: the title page's (the first
/// source) unnumbered, then each section's title 1, 2, … and its
/// subheadings 1.1, 1.2, …; a deeper heading is not numbered.
pub fn outline(sources: &[Source]) -> Vec<Vec<Heading>> {
    use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
    let mut taken = std::collections::HashSet::new();
    let mut section = 0;
    let mut out = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let mut headings = Vec::new();
        let mut sub = 0;
        let mut current: Option<(u8, String)> = None;
        if index > 0 {
            section += 1;
        }
        for event in Parser::new_ext(&source.text, markdown_options()) {
            match event {
                Event::Start(Tag::Heading { level, .. }) => {
                    let level = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    current = Some((level, String::new()));
                }
                Event::Text(text) | Event::Code(text) => {
                    if let Some((_, heading)) = &mut current {
                        heading.push_str(&text);
                    }
                }
                Event::End(TagEnd::Heading(_)) => {
                    let Some((level, text)) = current.take() else {
                        continue;
                    };
                    let number = match (index, level) {
                        (0, _) => String::new(),
                        (_, 1) => section.to_string(),
                        (_, 2) => {
                            sub += 1;
                            format!("{section}.{sub}")
                        }
                        _ => String::new(),
                    };
                    let base = slug(&text);
                    let mut slug = base.clone();
                    let mut n = 2;
                    while !taken.insert(slug.clone()) {
                        slug = format!("{base}-{n}");
                        n += 1;
                    }
                    headings.push(Heading {
                        level,
                        number,
                        text,
                        slug,
                    });
                }
                _ => {}
            }
        }
        out.push(headings);
    }
    out
}

/// The images the Markdown `text` links, by their link, in order.
pub fn image_links(text: &str) -> Vec<String> {
    use pulldown_cmark::{Event, Parser, Tag};
    Parser::new_ext(text, markdown_options())
        .filter_map(|event| match event {
            Event::Start(Tag::Image { dest_url, .. }) => Some(dest_url.to_string()),
            _ => None,
        })
        .collect()
}

/// Whether `link` is one of the IFU's own images: a PNG in [`IMAGES_DIR`],
/// named with lower case letters, digits and `-`.
pub fn is_own_image(link: &str) -> bool {
    link.strip_prefix("images/")
        .and_then(|name| name.strip_suffix(".png"))
        .is_some_and(|stem| {
            !stem.is_empty()
                && stem
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// The width and height a PNG's header gives, or `None` if `bytes` is no
/// PNG.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || !bytes.starts_with(SIGNATURE) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let word =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    Some((word(16), word(20)))
}

/// Escapes `text` for HTML text and attribute values.
pub(crate) fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Whether raw HTML in a source is allowed: only comments are, so that no
/// source can load anything.
pub(crate) fn is_comment(html: &str) -> bool {
    let html = html.trim();
    html.starts_with("<!--") && html.ends_with("-->")
}

/// Whether a link may go where `dest` says: to a heading of the IFU
/// (`#…`), or to a web page, which opens only when the reader follows it.
pub(crate) fn is_allowed_link(dest: &str) -> bool {
    dest.starts_with('#') || dest.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_file_lists_names_without_comments() {
        assert_eq!(
            read_order("# order\n01-a.md\n\n  02-b.md  \n"),
            ["01-a.md", "02-b.md"]
        );
    }

    #[test]
    fn slugs_are_lower_case_words() {
        assert_eq!(slug("Saving and Write Copies"), "saving-and-write-copies");
        assert_eq!(slug("Beam's-eye view & DRR"), "beam-s-eye-view-drr");
        assert_eq!(slug("…"), "section");
    }

    #[test]
    fn headings_are_numbered_after_the_title_page() {
        let sources = [
            Source {
                name: "00.md".into(),
                text: "# Title\n\n## Sub\n".into(),
            },
            Source {
                name: "01.md".into(),
                text: "# Intro\n\n## A\n\n### Deep\n\n## B\n".into(),
            },
            Source {
                name: "02.md".into(),
                text: "# Intro\n".into(),
            },
        ];
        let outline = outline(&sources);
        let numbers: Vec<Vec<(&str, &str)>> = outline
            .iter()
            .map(|headings| {
                headings
                    .iter()
                    .map(|h| (h.number.as_str(), h.slug.as_str()))
                    .collect()
            })
            .collect();
        assert_eq!(
            numbers,
            [
                vec![("", "title"), ("", "sub")],
                vec![("1", "intro"), ("1.1", "a"), ("", "deep"), ("1.2", "b")],
                vec![("2", "intro-2")],
            ]
        );
    }

    #[test]
    fn own_images_are_pngs_in_the_images_folder() {
        assert!(is_own_image("images/workspace.png"));
        assert!(is_own_image("images/bev-drr-2.png"));
        assert!(!is_own_image("images/Workspace.png"));
        assert!(!is_own_image("images/a/b.png"));
        assert!(!is_own_image("https://example.com/a.png"));
        assert!(!is_own_image("images/a.jpg"));
        assert!(!is_own_image("../images/a.png"));
    }

    #[test]
    fn a_png_header_gives_its_size() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&1440u32.to_be_bytes());
        png.extend_from_slice(&900u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((1440, 900)));
        assert_eq!(png_size(b"GIF89a"), None);
    }

    #[test]
    fn image_links_are_found() {
        assert_eq!(
            image_links("a ![One](images/one.png) and\n\n![Two](images/two.png \"t\")"),
            ["images/one.png", "images/two.png"]
        );
    }

    #[test]
    fn stamped_parts_are_filled_for_the_reader() {
        let docs = Docs {
            dir: PathBuf::new(),
            sections: vec![Source {
                name: "00.md".into(),
                text: "V <!-- ifu:version -->1.2.3<!-- /ifu:version -->, build <!-- ifu:build --><!-- /ifu:build --> of <!-- ifu:date --><!-- /ifu:date -->.".into(),
            }],
        };
        let stamp = Stamp {
            build: "abc".into(),
            date: "2026-12-13".into(),
        };
        assert_eq!(
            docs.reader_sources(&stamp).unwrap()[0].text,
            "V 1.2.3, build abc of 2026-12-13."
        );
        assert_eq!(docs.version().as_deref(), Some("1.2.3"));
    }

    #[test]
    fn the_stamp_prefers_the_environment_then_git() {
        // No git and no variables: unknown. The variables are not set in
        // this test, as the process's environment is shared.
        let empty = std::env::temp_dir().join(format!("ifu-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let stamp = Stamp::of_checkout(&empty);
        assert!(!stamp.build.is_empty() && !stamp.date.is_empty());
        std::fs::remove_dir_all(&empty).unwrap();
    }
}
