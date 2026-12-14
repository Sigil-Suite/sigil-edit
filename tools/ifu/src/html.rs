// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The IFU as one self-contained HTML file: every screenshot inline as a
//! data URL, the styles in the file, and a content security policy that
//! lets the page load nothing else. It reads in the light or dark scheme
//! the system asks for, and prints on white.
//!
//! The sources may hold no raw HTML except comments, link only to the IFU's
//! own headings and to `https://` pages (which open only when followed), and
//! show only the IFU's own images.

use std::fmt::Write as _;

use base64::Engine as _;
use pulldown_cmark::{BlockQuoteKind, Event, Parser, Tag, TagEnd};

use crate::{
    Docs, Heading, Stamp, escape_html, is_allowed_link, is_comment, is_own_image, markdown_options,
    outline, png_size,
};

/// The page's styles: light by default, dark when the system asks, and
/// plain on paper.
const CSS: &str = r#"
:root {
  color-scheme: light dark;
  --bg: #ffffff; --fg: #1d1d24; --muted: #5d5d6b; --line: #d9d9e3;
  --panel: #f5f5fa; --accent: #6a3fd1; --warn-bg: #fff6e5; --warn-line: #c98a00;
  --note-bg: #eef3ff; --note-line: #3f6fd1;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #17171c; --fg: #e9e9f0; --muted: #a3a3b3; --line: #3a3a46;
    --panel: #212129; --accent: #b39dff; --warn-bg: #33270d; --warn-line: #e0a526;
    --note-bg: #1c2438; --note-line: #7fa0f0;
  }
}
* { box-sizing: border-box; }
html { background: var(--bg); color: var(--fg); }
body {
  margin: 0 auto; max-width: 60rem; padding: 2rem 1.5rem 4rem;
  font: 16px/1.55 "IBM Plex Sans", "Segoe UI", system-ui, -apple-system, sans-serif;
}
a { color: var(--accent); }
h1, h2, h3, h4 { line-height: 1.25; margin: 1.6em 0 0.5em; }
h1 { font-size: 2.1rem; margin-top: 0; }
h2 { font-size: 1.6rem; border-bottom: 1px solid var(--line); padding-bottom: 0.3rem; }
h3 { font-size: 1.25rem; }
h4 { font-size: 1.05rem; }
.number { color: var(--muted); margin-right: 0.5em; }
code, pre { font-family: "IBM Plex Mono", ui-monospace, Consolas, monospace; font-size: 0.92em; }
code { background: var(--panel); border-radius: 4px; padding: 0.05em 0.3em; }
pre { background: var(--panel); border: 1px solid var(--line); border-radius: 6px; padding: 0.8rem; overflow-x: auto; }
pre code { background: none; padding: 0; }
table { border-collapse: collapse; margin: 1rem 0; width: 100%; font-size: 0.95em; }
th, td { border: 1px solid var(--line); padding: 0.35rem 0.6rem; text-align: left; vertical-align: top; }
th { background: var(--panel); }
img { display: block; max-width: 100%; height: auto; margin: 1rem 0 0.4rem;
  border: 1px solid var(--line); border-radius: 6px; }
blockquote { margin: 1rem 0; padding: 0.6rem 1rem; border-left: 4px solid var(--line); background: var(--panel); }
blockquote.warning, blockquote.caution { border-left-color: var(--warn-line); background: var(--warn-bg); }
blockquote.note, blockquote.important, blockquote.tip { border-left-color: var(--note-line); background: var(--note-bg); }
blockquote > p:first-child { margin-top: 0; }
blockquote > p:last-child { margin-bottom: 0; }
.alert { font-weight: 600; display: block; margin-bottom: 0.2rem; }
header.title { border: 1px solid var(--line); border-radius: 10px; background: var(--panel); padding: 2rem; margin-bottom: 2rem; }
nav.contents { margin: 2rem 0; }
nav.contents ol { list-style: none; padding-left: 0; }
nav.contents ol ol { padding-left: 1.6rem; }
nav.contents li { margin: 0.15rem 0; }
@media print {
  :root { --bg: #ffffff; --fg: #000000; --muted: #444444; --line: #bbbbbb; --panel: #f3f3f3;
    --accent: #000000; --warn-bg: #ffffff; --note-bg: #ffffff; }
  html, body { background: #ffffff; color: #000000; }
  body { max-width: none; padding: 0; font-size: 11pt; }
  a { text-decoration: none; }
  section.section { break-before: page; }
  h2, h3, h4 { break-after: avoid; }
  img, table, blockquote, pre { break-inside: avoid; }
  header.title { border: none; background: none; }
}
"#;

/// The page's content security policy: nothing may be loaded but the
/// page's own inline styles and images.
pub const CSP: &str = "default-src 'none'; img-src data:; style-src 'unsafe-inline'";

/// Renders `docs` as one HTML page, stamped with `stamp`.
pub fn render(docs: &Docs, stamp: &Stamp) -> Result<String, String> {
    let sources = docs.reader_sources(stamp)?;
    let outline = outline(&sources);
    let title = outline
        .first()
        .and_then(|headings| headings.first())
        .map(|heading| heading.text.clone())
        .unwrap_or_else(|| "Instructions for Use".to_owned());

    let mut body = String::new();
    for (index, (source, headings)) in sources.iter().zip(&outline).enumerate() {
        let html = render_source(docs, &source.text, headings, index == 0)
            .map_err(|e| format!("{}: {e}", source.name))?;
        if index == 0 {
            let _ = write!(body, "<header class=\"title\">\n{html}</header>\n");
            body.push_str(&contents(&outline[1..]));
            body.push_str("<main>\n");
        } else {
            let _ = write!(body, "<section class=\"section\">\n{html}</section>\n");
        }
    }
    body.push_str("</main>\n");

    Ok(format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\">\n\
         <title>{}</title>\n<style>{CSS}</style>\n</head>\n<body>\n{body}</body>\n</html>\n",
        escape_html(&title)
    ))
}

/// The table of contents: each section and its numbered subheadings.
fn contents(sections: &[Vec<Heading>]) -> String {
    let mut out =
        String::from("<nav class=\"contents\" aria-label=\"Contents\">\n<h2>Contents</h2>\n<ol>\n");
    for headings in sections {
        let mut subs = headings.iter().filter(|h| h.level == 2).peekable();
        let Some(top) = headings.iter().find(|h| h.level == 1) else {
            continue;
        };
        let _ = write!(
            out,
            "<li><a href=\"#{}\"><span class=\"number\">{}</span>{}</a>",
            top.slug,
            top.number,
            escape_html(&top.text)
        );
        if subs.peek().is_some() {
            out.push_str("\n<ol>\n");
            for sub in subs {
                let _ = writeln!(
                    out,
                    "<li><a href=\"#{}\"><span class=\"number\">{}</span>{}</a></li>",
                    sub.slug,
                    sub.number,
                    escape_html(&sub.text)
                );
            }
            out.push_str("</ol>\n");
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ol>\n</nav>\n");
    out
}

/// The heading tag a source heading of `level` becomes: the title page's
/// title is the page's `h1`, a section's title an `h2`, and so on.
fn tag_of(level: u8, title_page: bool) -> u8 {
    if title_page && level == 1 {
        1
    } else {
        (level + 1).min(6)
    }
}

/// One source as HTML. `headings` is its outline, in order.
fn render_source(
    docs: &Docs,
    text: &str,
    headings: &[Heading],
    title_page: bool,
) -> Result<String, String> {
    let mut out = String::new();
    let mut headings = headings.iter();
    let mut in_head = false;
    let mut image: Option<(String, String)> = None;
    let mut html_block = String::new();
    let mut in_html_block = false;
    let mut heading_level = 1;

    for event in Parser::new_ext(text, markdown_options()) {
        if let Some((_, alt)) = &mut image {
            match &event {
                Event::Text(text) | Event::Code(text) => {
                    alt.push_str(text);
                    continue;
                }
                Event::End(TagEnd::Image) => {}
                _ => continue,
            }
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => out.push_str("<p>"),
                Tag::Heading { level, .. } => {
                    let heading = headings
                        .next()
                        .ok_or("a heading the outline does not list")?;
                    heading_level = tag_of(level as u8, title_page);
                    let _ = write!(out, "<h{heading_level} id=\"{}\">", heading.slug);
                    if !heading.number.is_empty() {
                        let _ = write!(out, "<span class=\"number\">{}</span>", heading.number);
                    }
                }
                Tag::BlockQuote(kind) => match kind {
                    None => out.push_str("<blockquote>\n"),
                    Some(kind) => {
                        let (class, label) = alert(kind);
                        let _ = write!(
                            out,
                            "<blockquote class=\"{class}\">\n<span class=\"alert\">{label}</span>\n"
                        );
                    }
                },
                Tag::CodeBlock(_) => out.push_str("<pre><code>"),
                Tag::HtmlBlock => {
                    in_html_block = true;
                    html_block.clear();
                }
                Tag::List(Some(start)) if start != 1 => {
                    let _ = writeln!(out, "<ol start=\"{start}\">");
                }
                Tag::List(Some(_)) => out.push_str("<ol>\n"),
                Tag::List(None) => out.push_str("<ul>\n"),
                Tag::Item => out.push_str("<li>"),
                Tag::Table(_) => out.push_str("<table>\n"),
                Tag::TableHead => {
                    in_head = true;
                    out.push_str("<thead><tr>");
                }
                Tag::TableRow => out.push_str("<tr>"),
                Tag::TableCell => out.push_str(if in_head { "<th>" } else { "<td>" }),
                Tag::Emphasis => out.push_str("<em>"),
                Tag::Strong => out.push_str("<strong>"),
                Tag::Strikethrough => out.push_str("<del>"),
                Tag::Link { dest_url, .. } => {
                    if !is_allowed_link(&dest_url) {
                        return Err(format!(
                            "a link to {dest_url}: only #headings and https:// pages may be linked"
                        ));
                    }
                    let external = if dest_url.starts_with('#') {
                        ""
                    } else {
                        " rel=\"noopener noreferrer\""
                    };
                    let _ = write!(out, "<a href=\"{}\"{external}>", escape_html(&dest_url));
                }
                Tag::Image { dest_url, .. } => {
                    image = Some((dest_url.to_string(), String::new()));
                }
                other => return Err(format!("unsupported Markdown: {other:?}")),
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => out.push_str("</p>\n"),
                TagEnd::Heading(_) => {
                    let _ = writeln!(out, "</h{heading_level}>");
                }
                TagEnd::BlockQuote(_) => out.push_str("</blockquote>\n"),
                TagEnd::CodeBlock => out.push_str("</code></pre>\n"),
                TagEnd::HtmlBlock => {
                    in_html_block = false;
                    if !is_comment(&html_block) {
                        return Err(format!("raw HTML is not allowed: {}", html_block.trim()));
                    }
                }
                TagEnd::List(true) => out.push_str("</ol>\n"),
                TagEnd::List(false) => out.push_str("</ul>\n"),
                TagEnd::Item => out.push_str("</li>\n"),
                TagEnd::Table => out.push_str("</tbody></table>\n"),
                TagEnd::TableHead => {
                    in_head = false;
                    out.push_str("</tr></thead>\n<tbody>\n");
                }
                TagEnd::TableRow => out.push_str("</tr>\n"),
                TagEnd::TableCell => out.push_str(if in_head { "</th>" } else { "</td>" }),
                TagEnd::Emphasis => out.push_str("</em>"),
                TagEnd::Strong => out.push_str("</strong>"),
                TagEnd::Strikethrough => out.push_str("</del>"),
                TagEnd::Link => out.push_str("</a>"),
                TagEnd::Image => {
                    let (dest, alt) = image.take().ok_or("an image's end without its start")?;
                    out.push_str(&inline_image(docs, &dest, &alt)?);
                }
                other => return Err(format!("unsupported Markdown: {other:?}")),
            },
            Event::Text(text) => {
                if in_html_block {
                    html_block.push_str(&text);
                } else {
                    out.push_str(&escape_html(&text));
                }
            }
            Event::Code(code) => {
                let _ = write!(out, "<code>{}</code>", escape_html(&code));
            }
            Event::Html(html) => {
                if in_html_block {
                    html_block.push_str(&html);
                } else if !is_comment(&html) {
                    return Err(format!("raw HTML is not allowed: {}", html.trim()));
                }
            }
            Event::InlineHtml(html) => {
                if !is_comment(&html) {
                    return Err(format!("raw HTML is not allowed: {}", html.trim()));
                }
            }
            Event::SoftBreak => out.push('\n'),
            Event::HardBreak => out.push_str("<br>\n"),
            Event::Rule => out.push_str("<hr>\n"),
            other => return Err(format!("unsupported Markdown: {other:?}")),
        }
    }
    Ok(out)
}

/// The class and label of a GFM alert, such as `> [!WARNING]`.
fn alert(kind: BlockQuoteKind) -> (&'static str, &'static str) {
    match kind {
        BlockQuoteKind::Note => ("note", "Note"),
        BlockQuoteKind::Tip => ("tip", "Tip"),
        BlockQuoteKind::Important => ("important", "Important"),
        BlockQuoteKind::Warning => ("warning", "Warning"),
        BlockQuoteKind::Caution => ("caution", "Caution"),
    }
}

/// The `<img>` for the IFU's image at `dest`, inline as a data URL.
fn inline_image(docs: &Docs, dest: &str, alt: &str) -> Result<String, String> {
    if !is_own_image(dest) {
        return Err(format!(
            "the image {dest}: only PNGs in images/, named in lower case, may be shown"
        ));
    }
    let path = dest
        .split('/')
        .fold(docs.dir.clone(), |path, part| path.join(part));
    // A picture not drawn yet is named in its place, so the app still
    // builds while the screenshots are redrawn; `ifu check` fails on it.
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(format!(
            "<span class=\"missing\">[Picture missing: {}]</span>",
            escape_html(alt)
        ));
    };
    let (width, height) =
        png_size(&bytes).ok_or_else(|| format!("the image {dest} is not a PNG"))?;
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!(
        "<img src=\"data:image/png;base64,{data}\" alt=\"{}\" width=\"{width}\" height=\"{height}\">",
        escape_html(alt)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Source;
    use std::path::PathBuf;

    /// A folder for one test, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ifu-html-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("images")).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The smallest PNG header for a picture `width` × `height`.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png
    }

    fn docs(dir: &TempDir, sections: &[&str]) -> Docs {
        Docs {
            dir: dir.0.clone(),
            sections: sections
                .iter()
                .enumerate()
                .map(|(i, text)| Source {
                    name: format!("{i:02}.md"),
                    text: (*text).to_owned(),
                })
                .collect(),
        }
    }

    fn stamp() -> Stamp {
        Stamp {
            build: "abc123".into(),
            date: "2026-12-13".into(),
        }
    }

    #[test]
    fn renders_one_self_contained_page() {
        let dir = TempDir::new("page");
        std::fs::write(dir.0.join("images").join("shot.png"), png(1440, 900)).unwrap();
        let docs = docs(
            &dir,
            &[
                "# Sigil Edit\n\nBuild <!-- ifu:build --><!-- /ifu:build -->.\n",
                "<!-- a note -->\n# Getting started\n\n## The window\n\n![The workspace](images/shot.png)\n\n> [!WARNING]\n> Check it.\n\n| A | B |\n| --- | --- |\n| `x` | *y* |\n\nSee [the window](#the-window) and [the site](https://www.sigil-suite.com/factory/).\n",
            ],
        );
        let html = render(&docs, &stamp()).unwrap();
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<title>Sigil Edit</title>"));
        assert!(html.contains("Build abc123."));
        assert!(html.contains(
            "<h2 id=\"getting-started\"><span class=\"number\">1</span>Getting started</h2>"
        ));
        assert!(
            html.contains(
                "<a href=\"#the-window\"><span class=\"number\">1.1</span>The window</a>"
            )
        );
        assert!(html.contains("src=\"data:image/png;base64,"));
        assert!(html.contains("alt=\"The workspace\" width=\"1440\" height=\"900\""));
        assert!(html.contains("<blockquote class=\"warning\">"));
        assert!(html.contains("<th>A</th>") && html.contains("<td><code>x</code></td>"));
        // Light and dark, and print.
        assert!(html.contains("@media (prefers-color-scheme: dark)"));
        assert!(html.contains("@media print"));
        // Nothing to load: no external source, and a policy against any.
        assert!(html.contains(CSP));
        for attribute in ["src=\"http", "href=\"http://", "<link", "<script", "url("] {
            assert!(!html.contains(attribute), "{attribute}");
        }
        assert!(!html.contains("a note"), "comments are dropped");
    }

    #[test]
    fn a_missing_picture_is_named_in_its_place() {
        let dir = TempDir::new("missing");
        let html = render(
            &docs(&dir, &["# T\n", "# A\n\n![The window](images/gone.png)\n"]),
            &stamp(),
        )
        .unwrap();
        assert!(html.contains("[Picture missing: The window]"));
    }

    #[test]
    fn raw_html_and_foreign_images_are_refused() {
        let dir = TempDir::new("refused");
        for (text, why) in [
            ("# A\n\n<img src=\"https://x/a.png\">\n", "raw HTML"),
            ("# A\n\nx <b>y</b>\n", "raw HTML"),
            ("# A\n\n![x](https://example.com/a.png)\n", "only PNGs"),
            ("# A\n\n[x](other.md)\n", "only #headings"),
            ("# A\n\n[x](http://example.com/)\n", "only #headings"),
        ] {
            let error = render(&docs(&dir, &["# T\n", text]), &stamp()).unwrap_err();
            assert!(error.contains(why), "{text:?}: {error}");
        }
    }
}
