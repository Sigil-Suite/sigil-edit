// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The IFU as the input for its PDF: one Typst file, `ifu.typ`, with the
//! screenshots copied beside it in `images/`. The release pipeline compiles
//! it with a pinned Typst (`ci/templates/ifu.yml`), with the IBM Plex fonts
//! the app ships on its font path; `cargo` never calls Typst.
//!
//! The sources are the same as the HTML's, with the same headings and
//! numbers, so the two read alike.

use std::fmt::Write as _;
use std::path::Path;

use pulldown_cmark::{BlockQuoteKind, Event, Parser, Tag, TagEnd};

use crate::{
    Docs, Heading, IMAGES_DIR, Stamp, is_allowed_link, is_comment, is_own_image, markdown_options,
    outline,
};

/// The name of the Typst file [`write`] writes.
pub const TYPST_FILE: &str = "ifu.typ";

/// The page set-up and the helpers the body uses.
const PREAMBLE: &str = r##"// The Instructions for Use of SigilEdit, written by `cargo run -p ifu -- build`
// from docs/ifu. Do not edit: edit the sources and build again.
#set document(title: TITLE, author: "Sigil Suite")
#set page(paper: "a4", margin: (x: 2cm, y: 2.2cm), numbering: "1 / 1",
  footer: context [
    #set text(size: 8pt, fill: luma(90))
    #TITLE #h(1fr) #counter(page).display("1 / 1", both: true)
  ])
#set text(font: ("IBM Plex Sans", "Libertinus Serif"), size: 10pt, lang: "en")
#set par(justify: false, leading: 0.6em)
#show raw: set text(font: ("IBM Plex Mono", "DejaVu Sans Mono"), size: 9pt)
#show heading: set block(above: 1.4em, below: 0.7em)
#show heading.where(level: 1): it => { pagebreak(weak: true); it }
#show link: set text(fill: rgb("#4b2aa8"))
#set table(stroke: 0.5pt + luma(170), inset: 5pt)
#show table.cell.where(y: 0): set text(weight: "semibold")
#let alert(label, body) = block(width: 100%, inset: 8pt, radius: 3pt,
  stroke: (left: 3pt + rgb("#c98a00")), fill: rgb("#fff6e5"))[*#label* \ #body]
#let shot(path, alt) = figure(image(path, width: 100%, alt: alt))
"##;

/// Escapes `text` for Typst markup: every character with a meaning there
/// is written with a backslash.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '#'
                | '*'
                | '_'
                | '`'
                | '$'
                | '<'
                | '>'
                | '@'
                | '['
                | ']'
                | '~'
                | '/'
                | '='
                | '-'
                | '+'
                | '"'
                | '\''
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `text` as a Typst string literal.
fn string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Writes the Typst input for `docs`, stamped with `stamp`, into `out`: the
/// Typst file and the images it shows. Returns the Typst file's path.
pub fn write(docs: &Docs, stamp: &Stamp, out: &Path) -> Result<std::path::PathBuf, String> {
    let typst = render(docs, stamp)?;
    let images = out.join(IMAGES_DIR);
    std::fs::create_dir_all(&images).map_err(|e| format!("{}: {e}", images.display()))?;
    for source in docs.reader_sources(stamp)? {
        for link in crate::image_links(&source.text) {
            let name = link.trim_start_matches("images/");
            let from = docs.dir.join(IMAGES_DIR).join(name);
            std::fs::copy(&from, images.join(name))
                .map_err(|e| format!("{}: {e}", from.display()))?;
        }
    }
    let file = out.join(TYPST_FILE);
    std::fs::write(&file, typst).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

/// The Typst file for `docs`, stamped with `stamp`.
pub fn render(docs: &Docs, stamp: &Stamp) -> Result<String, String> {
    let sources = docs.reader_sources(stamp)?;
    let outline = outline(&sources);
    let title = outline
        .first()
        .and_then(|headings| headings.first())
        .map(|heading| heading.text.clone())
        .unwrap_or_else(|| "Instructions for Use".to_owned());
    let mut out = format!("#let TITLE = {}\n{PREAMBLE}\n", string(&title));
    for (index, (source, headings)) in sources.iter().zip(&outline).enumerate() {
        let body = render_source(&source.text, headings, index == 0)
            .map_err(|e| format!("{}: {e}", source.name))?;
        if index == 0 {
            let _ = write!(
                out,
                "#block(width: 100%, inset: (y: 3cm))[\n{body}]\n#pagebreak()\n\
                 #outline(title: [Contents], depth: 2)\n\n"
            );
        } else {
            out.push_str(&body);
            out.push('\n');
        }
    }
    Ok(out)
}

/// What a list is being written in.
struct List {
    /// The next item's number, for a numbered list.
    number: Option<u64>,
}

/// One source as Typst. `headings` is its outline, in order.
fn render_source(text: &str, headings: &[Heading], title_page: bool) -> Result<String, String> {
    let mut out = String::new();
    let mut headings = headings.iter();
    let mut lists: Vec<List> = Vec::new();
    let mut image: Option<(String, String)> = None;
    let mut html_block = String::new();
    let mut in_html_block = false;
    let mut in_code_block = false;
    let mut code = String::new();
    let mut heading: Option<&Heading> = None;
    let mut item_paragraphs = 0;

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
        if in_code_block {
            match event {
                Event::Text(text) => {
                    code.push_str(&text);
                    continue;
                }
                Event::End(TagEnd::CodeBlock) => {
                    in_code_block = false;
                    let _ = write!(out, "#raw(block: true, {})\n\n", string(code.trim_end()));
                    continue;
                }
                _ => return Err("unsupported Markdown in a code block".to_owned()),
            }
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    if !lists.is_empty() {
                        item_paragraphs += 1;
                        if item_paragraphs > 1 {
                            out.push_str(" #parbreak() ");
                        }
                    }
                }
                Tag::Heading { level, .. } => {
                    let found = headings
                        .next()
                        .ok_or("a heading the outline does not list")?;
                    heading = Some(found);
                    if title_page && level as u8 == 1 {
                        out.push_str("#text(size: 26pt, weight: \"semibold\")[");
                    } else {
                        let _ = write!(out, "{} ", "=".repeat(level as usize));
                        if !found.number.is_empty() {
                            let _ = write!(out, "{}#h(0.6em)", escape(&found.number));
                        }
                    }
                }
                Tag::BlockQuote(kind) => {
                    let label = match kind {
                        None => "Note",
                        Some(BlockQuoteKind::Note) => "Note",
                        Some(BlockQuoteKind::Tip) => "Tip",
                        Some(BlockQuoteKind::Important) => "Important",
                        Some(BlockQuoteKind::Warning) => "Warning",
                        Some(BlockQuoteKind::Caution) => "Caution",
                    };
                    let _ = write!(out, "#alert([{label}])[");
                }
                Tag::CodeBlock(_) => {
                    in_code_block = true;
                    code.clear();
                }
                Tag::HtmlBlock => {
                    in_html_block = true;
                    html_block.clear();
                }
                Tag::List(start) => {
                    if !lists.is_empty() {
                        out.push('\n');
                    }
                    lists.push(List { number: start });
                }
                Tag::Item => {
                    item_paragraphs = 0;
                    let depth = lists.len().saturating_sub(1);
                    let list = lists.last_mut().ok_or("an item outside a list")?;
                    let marker = match &mut list.number {
                        Some(number) => {
                            let marker = format!("{number}.");
                            *number += 1;
                            marker
                        }
                        None => "-".to_owned(),
                    };
                    let _ = write!(out, "{}{marker} ", "  ".repeat(depth));
                }
                Tag::Table(alignments) => {
                    let _ = writeln!(out, "#table(columns: {},", alignments.len());
                }
                Tag::TableHead => out.push_str("  table.header("),
                Tag::TableRow => out.push_str("  "),
                Tag::TableCell => out.push('['),
                Tag::Emphasis => out.push_str("#emph["),
                Tag::Strong => out.push_str("#strong["),
                Tag::Strikethrough => out.push_str("#strike["),
                Tag::Link { dest_url, .. } => {
                    if !is_allowed_link(&dest_url) {
                        return Err(format!(
                            "a link to {dest_url}: only #headings and https:// pages may be linked"
                        ));
                    }
                    match dest_url.strip_prefix('#') {
                        Some(label) => {
                            let _ = write!(out, "#link(<{label}>)[");
                        }
                        None => {
                            let _ = write!(out, "#link({})[", string(&dest_url));
                        }
                    }
                }
                Tag::Image { dest_url, .. } => {
                    image = Some((dest_url.to_string(), String::new()));
                }
                other => return Err(format!("unsupported Markdown: {other:?}")),
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => {
                    if lists.is_empty() {
                        out.push_str("\n\n");
                    }
                }
                TagEnd::Heading(_) => {
                    let found = heading.take().ok_or("a heading's end without its start")?;
                    if title_page && found.level == 1 {
                        out.push_str("]\n\n");
                    } else {
                        let _ = write!(out, " <{}>\n\n", found.slug);
                    }
                }
                TagEnd::BlockQuote(_) => out.push_str("]\n\n"),
                TagEnd::CodeBlock => {}
                TagEnd::HtmlBlock => {
                    in_html_block = false;
                    if !is_comment(&html_block) {
                        return Err(format!("raw HTML is not allowed: {}", html_block.trim()));
                    }
                }
                TagEnd::List(_) => {
                    lists.pop();
                    if lists.is_empty() {
                        out.push('\n');
                    }
                }
                TagEnd::Item => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                TagEnd::Table => out.push_str(")\n\n"),
                TagEnd::TableHead => out.push_str("),\n"),
                TagEnd::TableRow => out.push('\n'),
                TagEnd::TableCell => out.push_str("], "),
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                    out.push(']')
                }
                TagEnd::Image => {
                    let (dest, alt) = image.take().ok_or("an image's end without its start")?;
                    if !is_own_image(&dest) {
                        return Err(format!(
                            "the image {dest}: only PNGs in images/, named in lower case, may be shown"
                        ));
                    }
                    let _ = write!(out, "\n#shot({}, {})\n", string(&dest), string(&alt));
                }
                other => return Err(format!("unsupported Markdown: {other:?}")),
            },
            Event::Text(text) => {
                if in_html_block {
                    html_block.push_str(&text);
                } else {
                    out.push_str(&escape(&text));
                }
            }
            Event::Code(code) => {
                let _ = write!(out, "#raw({})", string(&code));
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
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push_str(" \\\n"),
            Event::Rule => out.push_str("#line(length: 100%, stroke: 0.5pt + luma(170))\n\n"),
            other => return Err(format!("unsupported Markdown: {other:?}")),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Source;
    use std::path::PathBuf;

    fn docs(sections: &[&str]) -> Docs {
        Docs {
            dir: PathBuf::new(),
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
    fn markup_characters_are_escaped() {
        assert_eq!(escape("a#b*c_d"), "a\\#b\\*c\\_d");
        assert_eq!(escape("https://x"), "https:\\/\\/x");
        assert_eq!(escape("Ctrl+Shift+O"), "Ctrl\\+Shift\\+O");
        assert_eq!(string("a \"b\"\\"), "\"a \\\"b\\\"\\\\\"");
    }

    #[test]
    fn renders_headings_lists_tables_and_images() {
        let typst = render(
            &docs(&[
                "# Sigil Edit\n\nBuild <!-- ifu:build --><!-- /ifu:build -->.\n",
                "# Getting started\n\n## The window\n\n- one\n- two\n  1. deep\n\n| A | B |\n| --- | --- |\n| `x` | *y* |\n\n![The workspace](images/shot.png)\n\n> [!WARNING]\n> Check [it](#the-window).\n",
            ]),
            &stamp(),
        )
        .unwrap();
        assert!(typst.starts_with("#let TITLE = \"Sigil Edit\""));
        assert!(typst.contains("#text(size: 26pt, weight: \"semibold\")[Sigil Edit]"));
        assert!(typst.contains("Build abc123."));
        assert!(typst.contains("#outline("));
        assert!(typst.contains("= 1#h(0.6em)Getting started <getting-started>"));
        assert!(typst.contains("== 1.1#h(0.6em)The window <the-window>"));
        assert!(typst.contains("- one\n- two\n  1. deep\n"), "{typst}");
        assert!(typst.contains(
            "#table(columns: 2,\n  table.header([A], [B], ),\n  [#raw(\"x\")], [#emph[y]], \n)"
        ));
        assert!(typst.contains("#shot(\"images/shot.png\", \"The workspace\")"));
        assert!(typst.contains("#alert([Warning])[Check #link(<the-window>)[it]."));
    }

    #[test]
    fn raw_html_is_refused() {
        assert!(render(&docs(&["# T\n", "# A\n\n<b>x</b>\n"]), &stamp()).is_err());
    }
}
