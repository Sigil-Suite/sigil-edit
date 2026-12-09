// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading tables out of the Standard's DocBook XML.

use std::collections::HashMap;

use roxmltree::{Document, Node};

/// The DocBook 5 namespace.
pub const DOCBOOK_NS: &str = "http://docbook.org/ns/docbook";

/// The namespace of `xml:id`.
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// One cell of a table body row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The cell's text, normalised by [`normalize`].
    pub text: String,
    /// The `xml:id` of the cell's first paragraph, if it has one.
    pub xml_id: Option<String>,
}

/// `text` with the zero-width spaces the DocBook source puts in keywords and
/// UIDs removed, every run of whitespace made one space, and no leading or
/// trailing space.
pub fn normalize(text: &str) -> String {
    text.replace('\u{200B}', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `node` is the DocBook element `name`.
pub fn is_docbook(node: &Node, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node.tag_name().namespace() == Some(DOCBOOK_NS)
}

/// The `xml:id` of `node`, if it has one.
pub fn xml_id<'a>(node: &Node<'a, '_>) -> Option<&'a str> {
    node.attribute((XML_NS, "id"))
}

/// The book's subtitle, such as `DICOM PS3.6 2026c - Data Dictionary`.
pub fn subtitle(doc: &Document) -> Option<String> {
    doc.root_element()
        .children()
        .find(|n| is_docbook(n, "subtitle"))
        .map(|n| {
            normalize(
                &n.descendants()
                    .filter(|d| d.is_text())
                    .filter_map(|d| d.text())
                    .collect::<String>(),
            )
        })
}

/// The body rows of the table whose `xml:id` is `table_id`, each as its
/// cells. An error if there is no such table.
pub fn table_rows(doc: &Document, table_id: &str) -> Result<Vec<Vec<Cell>>, String> {
    let table = doc
        .descendants()
        .find(|n| is_docbook(n, "table") && xml_id(n) == Some(table_id))
        .ok_or_else(|| format!("there is no table {table_id}"))?;
    let rows = table
        .children()
        .filter(|n| is_docbook(n, "tbody"))
        .flat_map(|body| body.children().filter(|n| is_docbook(n, "tr")))
        .map(|tr| {
            tr.children()
                .filter(|n| is_docbook(n, "td"))
                .map(|td| Cell {
                    text: normalize(
                        &td.descendants()
                            .filter(|d| d.is_text())
                            .filter_map(|d| d.text())
                            .collect::<String>(),
                    ),
                    xml_id: td
                        .descendants()
                        .find(|n| is_docbook(n, "para"))
                        .and_then(|p| xml_id(&p))
                        .map(str::to_owned),
                })
                .collect()
        })
        .collect();
    Ok(rows)
}

/// Every element of a document with an `xml:id`, found by it in one pass, so
/// that a large part such as PS3.3 is not scanned once per lookup.
pub struct Index<'a, 'input> {
    doc: &'a Document<'input>,
    by_id: HashMap<&'a str, Node<'a, 'input>>,
}

impl<'a, 'input> Index<'a, 'input> {
    /// The index of `doc`.
    pub fn new(doc: &'a Document<'input>) -> Self {
        let by_id = doc
            .descendants()
            .filter_map(|node| xml_id(&node).map(|id| (id, node)))
            .collect();
        Self { doc, by_id }
    }

    /// The document indexed.
    pub fn doc(&self) -> &'a Document<'input> {
        self.doc
    }

    /// The element whose `xml:id` is `id`.
    pub fn get(&self, id: &str) -> Option<Node<'a, 'input>> {
        self.by_id.get(id).copied()
    }

    /// The table whose `xml:id` is `id`, or an error naming it.
    pub fn table(&self, id: &str) -> Result<Node<'a, 'input>, String> {
        self.get(id)
            .filter(|n| is_docbook(n, "table"))
            .ok_or_else(|| format!("there is no table {id}"))
    }
}

/// A table's label as the Standard writes it, such as `C.8-50`: its `label`
/// attribute, or else its `xml:id` without the `table_` prefix. The `xml:id`
/// does not always follow the label (`table_PS3.3_C.8.32-1` is `C.8.32-1`).
pub fn table_label(table: &Node) -> String {
    match table.attribute("label").map(str::trim) {
        Some(label) if !label.is_empty() => label.to_owned(),
        _ => {
            let id = xml_id(table).unwrap_or_default();
            id.strip_prefix("table_").unwrap_or(id).to_owned()
        }
    }
}

/// A table's title: its caption, or its title.
pub fn table_title(table: &Node) -> String {
    table
        .children()
        .find(|n| is_docbook(n, "caption") || is_docbook(n, "title"))
        .map(|n| cell_text(&n))
        .unwrap_or_default()
}

/// The texts of the cells of a table's first header row.
pub fn table_headers(table: &Node) -> Vec<String> {
    table
        .children()
        .filter(|n| is_docbook(n, "thead"))
        .flat_map(|head| head.children().filter(|n| is_docbook(n, "tr")))
        .next()
        .map(|tr| {
            tr.children()
                .filter(|n| is_docbook(n, "th") || is_docbook(n, "td"))
                .map(|th| cell_text(&th))
                .collect()
        })
        .unwrap_or_default()
}

/// The body rows of a table, each as its cell elements. A cell that spans
/// several rows (`rowspan`) is repeated in each, in its column; a cell that
/// spans several columns is one cell.
pub fn body_rows<'a, 'input>(table: &Node<'a, 'input>) -> Vec<Vec<Node<'a, 'input>>> {
    let mut rows = Vec::new();
    // For each column, a cell still spanning down and the rows it has left.
    let mut spanning: Vec<Option<(Node<'a, 'input>, usize)>> = Vec::new();
    let trs = table
        .children()
        .filter(|n| is_docbook(n, "tbody"))
        .flat_map(|body| body.children().filter(|n| is_docbook(n, "tr")));
    for tr in trs {
        let mut row = Vec::new();
        let mut column = 0;
        for td in tr.children().filter(|n| is_docbook(n, "td")) {
            take_spanning(&mut row, &mut column, &mut spanning);
            row.push(td);
            let span: usize = td
                .attribute("rowspan")
                .and_then(|r| r.parse().ok())
                .unwrap_or(1);
            if spanning.len() <= column {
                spanning.resize(column + 1, None);
            }
            if span > 1 {
                spanning[column] = Some((td, span - 1));
            }
            column += 1;
        }
        take_spanning(&mut row, &mut column, &mut spanning);
        rows.push(row);
    }
    rows
}

/// Puts the cells spanning down into `column` and the columns after it into
/// `row`, until a column with none.
fn take_spanning<'a, 'input>(
    row: &mut Vec<Node<'a, 'input>>,
    column: &mut usize,
    spanning: &mut [Option<(Node<'a, 'input>, usize)>],
) {
    while let Some(Some((cell, left))) = spanning.get_mut(*column) {
        row.push(*cell);
        *left -= 1;
        if *left == 0 {
            spanning[*column] = None;
        }
        *column += 1;
    }
}

/// The text of a cell or other element, normalised by [`normalize`].
/// Cross-references, which are empty elements, give no text: see [`render`].
pub fn cell_text(node: &Node) -> String {
    normalize(
        &node
            .descendants()
            .filter(|d| d.is_text())
            .filter_map(|d| d.text())
            .collect::<String>(),
    )
}

/// The text of an element as the Standard prints it, normalised by
/// [`normalize`]: each `xref` is replaced by its target's label or title as
/// its `xrefstyle` asks, and each `olink` to another part by a reference to
/// it, such as `CID 7458` or `PS3.5 Section 6.2`.
pub fn render(index: &Index, node: &Node) -> String {
    let mut out = String::new();
    render_into(index, node, &mut out);
    normalize(&out)
}

fn render_into(index: &Index, node: &Node, out: &mut String) {
    for child in node.children() {
        render_inline(index, &child, out);
    }
}

/// Renders one node as inline text into `out`, as [`render`] does.
fn render_inline(index: &Index, node: &Node, out: &mut String) {
    if node.is_text() {
        out.push_str(node.text().unwrap_or_default());
    } else if is_docbook(node, "xref") {
        out.push_str(&xref_text(index, node));
    } else if is_docbook(node, "olink") {
        out.push_str(&olink_text(node));
    } else if node.is_element() {
        render_into(index, node, out);
    }
}

/// The text of a cell as plain paragraphs, each rendered as [`render`]
/// does: each `para` is a paragraph (text around a block nested in it is a
/// paragraph of its own); each item of an `itemizedlist` starts `- ` and of
/// an `orderedlist` `1. `, `2. ` …; a `variablelist` gives its title, then
/// `TERM: text` per entry; a `note` gives `Note`, then its contents. Empty
/// paragraphs are dropped.
pub fn render_blocks(index: &Index, node: &Node) -> Vec<String> {
    let mut blocks = Blocks::default();
    blocks.children(index, node);
    blocks.flush();
    blocks.done
}

/// The paragraphs rendered so far, and the inline text of the one being
/// read.
#[derive(Default)]
struct Blocks {
    done: Vec<String>,
    inline: String,
}

impl Blocks {
    fn flush(&mut self) {
        let text = normalize(&std::mem::take(&mut self.inline));
        if !text.is_empty() {
            self.done.push(text);
        }
    }

    fn children(&mut self, index: &Index, node: &Node) {
        for child in node.children() {
            self.node(index, &child);
        }
    }

    fn node(&mut self, index: &Index, node: &Node) {
        let block = |name: &str| is_docbook(node, name);
        if block("para") || block("simpara") || block("listitem") {
            self.flush();
            self.children(index, node);
            self.flush();
        } else if block("itemizedlist") || block("orderedlist") {
            self.flush();
            self.title(index, node);
            let ordered = block("orderedlist");
            let items = node.children().filter(|n| is_docbook(n, "listitem"));
            for (number, item) in items.enumerate() {
                let marker = if ordered {
                    format!("{}. ", number + 1)
                } else {
                    "- ".to_owned()
                };
                self.prefixed(index, &item, &marker);
            }
        } else if block("variablelist") {
            self.flush();
            self.title(index, node);
            for entry in node.children().filter(|n| is_docbook(n, "varlistentry")) {
                let term = entry
                    .children()
                    .filter(|n| is_docbook(n, "term"))
                    .map(|t| render(index, &t))
                    .collect::<Vec<_>>()
                    .join(", ");
                let start = self.done.len();
                for item in entry.children().filter(|n| is_docbook(n, "listitem")) {
                    self.node(index, &item);
                }
                if start < self.done.len() {
                    self.done[start] = format!("{term}: {}", self.done[start]);
                } else if !term.is_empty() {
                    self.done.push(term);
                }
            }
        } else if block("note") {
            self.flush();
            let start = self.done.len();
            self.title(index, node);
            if self.done.len() == start {
                self.done.push("Note".to_owned());
            }
            for child in node.children().filter(|n| !is_docbook(n, "title")) {
                self.node(index, &child);
            }
            self.flush();
        } else if block("title") {
            // A list's or note's title is read by `title`.
        } else {
            render_inline(index, node, &mut self.inline);
        }
    }

    /// The `title` of a list or note, as a paragraph of its own.
    fn title(&mut self, index: &Index, node: &Node) {
        if let Some(title) = node.children().find(|n| is_docbook(n, "title")) {
            self.inline.push_str(&render(index, &title));
            self.flush();
        }
    }

    /// Renders `item`, its first paragraph starting with `marker`.
    fn prefixed(&mut self, index: &Index, item: &Node, marker: &str) {
        let start = self.done.len();
        self.node(index, item);
        if start < self.done.len() {
            self.done[start] = format!("{marker}{}", self.done[start]);
        }
    }
}

/// What the Standard calls a kind of target: `Section`, `Table` and so on.
fn kind_name(target: &Node) -> &'static str {
    match target.tag_name().name() {
        "table" => "Table",
        "figure" => "Figure",
        "note" => "Note",
        "example" => "Example",
        "chapter" => "Chapter",
        "appendix" => "Annex",
        "equation" => "Equation",
        _ => "Section",
    }
}

fn xref_text(index: &Index, xref: &Node) -> String {
    let linkend = xref.attribute("linkend").unwrap_or_default();
    let Some(target) = index.get(linkend) else {
        return linkend.to_owned();
    };
    // An item of a numbered list, such as one of a section's notes, is
    // printed as its number: `See Note <xref …/>` reads `See Note 2`.
    let item_number = target
        .parent()
        .filter(|list| is_docbook(&target, "listitem") && is_docbook(list, "orderedlist"))
        .map(|_| {
            // `prev_siblings` starts with the node itself.
            let before = target
                .prev_siblings()
                .skip(1)
                .filter(|n| is_docbook(n, "listitem"))
                .count();
            (before + 1).to_string()
        });
    let label = item_number
        .as_deref()
        .unwrap_or_else(|| target.attribute("label").unwrap_or_default().trim());
    let title = if is_docbook(&target, "table") {
        table_title(&target)
    } else {
        // A glossary entry is printed as its term.
        let heading = if is_docbook(&target, "glossentry") {
            "glossterm"
        } else {
            "title"
        };
        target
            .children()
            .find(|n| is_docbook(n, heading))
            .map(|n| cell_text(&n))
            .unwrap_or_default()
    };
    let labelled = if label.is_empty() {
        title.clone()
    } else if item_number.is_some() {
        label.to_owned()
    } else {
        format!("{} {label}", kind_name(&target))
    };
    let style = xref.attribute("xrefstyle").unwrap_or_default().trim();
    if let Some(template) = style.strip_prefix("template:") {
        return template.replace("%n", label).replace("%t", &title);
    }
    let words = style
        .strip_prefix("select:")
        .or_else(|| style.strip_prefix("Select:"))
        .unwrap_or(style);
    let parts: Vec<String> = words
        .split_whitespace()
        .filter_map(|word| match word {
            "label" => Some(labelled.clone()),
            "labelnumber" => Some(label.to_owned()),
            "title" => Some(title.clone()),
            "quotedtitle" => Some(format!("“{title}”")),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        labelled
    } else {
        parts.join(" ")
    }
}

fn olink_text(olink: &Node) -> String {
    let doc = olink.attribute("targetdoc").unwrap_or_default();
    let ptr = olink.attribute("targetptr").unwrap_or_default();
    let own = cell_text(olink);
    if !own.is_empty() {
        return own;
    }
    if let Some(cid) = ptr.strip_prefix("sect_CID_") {
        return format!("CID {cid}");
    }
    if let Some(tid) = ptr.strip_prefix("sect_TID_") {
        return format!("TID {tid}");
    }
    for (prefix, kind) in [
        ("sect_", "Section"),
        ("table_", "Table"),
        ("chapter_", "Chapter"),
        ("figure_", "Figure"),
    ] {
        if let Some(label) = ptr.strip_prefix(prefix) {
            return format!("{doc} {kind} {label}");
        }
    }
    doc.to_owned()
}

/// A link in a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// An `xref` to an element of the same part, by its `xml:id`.
    Xref(String),
    /// An `olink` to another part: its `targetdoc` and `targetptr`.
    Olink(String, String),
}

/// The links of a cell, in document order.
pub fn cell_links(node: &Node) -> Vec<Link> {
    node.descendants()
        .filter_map(|n| {
            if is_docbook(&n, "xref") {
                Some(Link::Xref(n.attribute("linkend")?.to_owned()))
            } else if is_docbook(&n, "olink") {
                Some(Link::Olink(
                    n.attribute("targetdoc").unwrap_or_default().to_owned(),
                    n.attribute("targetptr").unwrap_or_default().to_owned(),
                ))
            } else {
                None
            }
        })
        .collect()
}

/// The first `xml:id` of a paragraph in a cell.
pub fn first_xml_id(node: &Node) -> Option<String> {
    node.descendants()
        .filter(|n| is_docbook(n, "para"))
        .find_map(|p| xml_id(&p).map(str::to_owned))
}

/// One `variablelist`: its title and its entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableList {
    /// The title as written, such as `Enumerated Values:`.
    pub title: String,
    /// Each term, with the first `xml:id` in its entry, or the list's
    /// `xml:id` if the entry has none.
    pub entries: Vec<(String, Option<String>)>,
}

/// The variable lists of an element. With `own_section` set, the element is
/// a section and only its own lists are read, not those of its subsections
/// or of the cells of its tables.
pub fn variable_lists(node: &Node, own_section: bool) -> Vec<VariableList> {
    node.descendants()
        .filter(|n| is_docbook(n, "variablelist"))
        .filter(|list| {
            !own_section
                || list
                    .ancestors()
                    .find(|a| is_docbook(a, "section") || is_docbook(a, "table"))
                    .is_some_and(|holder| holder == *node)
        })
        .map(|list| {
            let title = list
                .children()
                .find(|n| is_docbook(n, "title"))
                .map(|t| cell_text(&t))
                .unwrap_or_default();
            let list_id = xml_id(&list).map(str::to_owned);
            let entries = list
                .children()
                .filter(|n| is_docbook(n, "varlistentry"))
                .map(|entry| {
                    let term = entry
                        .children()
                        .find(|n| is_docbook(n, "term"))
                        .map(|t| cell_text(&t))
                        .unwrap_or_default();
                    let id = entry
                        .descendants()
                        .find_map(|d| xml_id(&d).map(str::to_owned))
                        .or_else(|| list_id.clone());
                    (term, id)
                })
                .collect();
            VariableList { title, entries }
        })
        .collect()
}

/// The nesting depth of a name in a module table, given by the `>` before
/// it, and the name without them. Spaces between the `>` are ignored.
pub fn nesting(name: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = name.trim_start();
    while let Some(after) = rest.strip_prefix('>') {
        depth += 1;
        rest = after.trim_start();
    }
    (depth, rest)
}

/// The `xml:id` of the table an `Include` cell brings in: the cell's text,
/// after its `>` markers, starts with `Include`, and the cell links to one
/// table. `None` if the cell is not an include of a table; an error if it
/// links to several.
pub fn include_target(cell: &Node) -> Result<Option<String>, String> {
    if !nesting(&cell_text(cell)).1.starts_with("Include") {
        return Ok(None);
    }
    let tables: Vec<String> = cell_links(cell)
        .into_iter()
        .filter_map(|link| match link {
            Link::Xref(id) if id.starts_with("table_") => Some(id),
            _ => None,
        })
        .collect();
    match tables.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        _ => Err(format!("an include names {} tables", tables.len())),
    }
}

/// The number in a link target `sect_CID_n`, if it is one.
fn cid_target(target: &str) -> Option<String> {
    target
        .strip_prefix("sect_CID_")
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_owned)
}

/// The numbers of the PS3.16 context groups a cell links to, each once, in
/// document order, such as `7458` for
/// `<olink targetdoc="PS3.16" targetptr="sect_CID_7458"/>`.
pub fn cids(cell: &Node) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for link in cell_links(cell) {
        if let Link::Olink(doc, ptr) = link
            && doc == "PS3.16"
            && let Some(cid) = cid_target(&ptr)
            && !found.contains(&cid)
        {
            found.push(cid);
        }
    }
    found
}

/// The number of the first PS3.16 context group a cell links to: the first
/// of [`cids`].
pub fn cid(cell: &Node) -> Option<String> {
    cids(cell).into_iter().next()
}

/// The number of the first context group a cell of PS3.16 itself links to,
/// by an `xref` to `sect_CID_n` or an `olink` to it: what an `Include` row
/// of a context group table names.
pub fn cid_link(cell: &Node) -> Option<String> {
    cell_links(cell).into_iter().find_map(|link| match link {
        Link::Xref(target) => cid_target(&target),
        Link::Olink(doc, ptr) if doc.is_empty() || doc == "PS3.16" => cid_target(&ptr),
        Link::Olink(..) => None,
    })
}

/// The first table under the section `sect_id`, in document order, that
/// `accept` takes. An error if there is no such section or no such table.
pub fn resolve_section<'a, 'input>(
    index: &Index<'a, 'input>,
    sect_id: &str,
    accept: impl Fn(&Node<'a, 'input>) -> bool,
) -> Result<Node<'a, 'input>, String> {
    let section = index
        .get(sect_id)
        .ok_or_else(|| format!("there is no section {sect_id}"))?;
    section
        .descendants()
        .filter(|n| is_docbook(n, "table"))
        .find(|t| accept(t))
        .ok_or_else(|| format!("section {sect_id} has no table of the kind wanted"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<book xmlns="http://docbook.org/ns/docbook" xml:id="PS3.6">
  <title>PS3.6</title>
  <subtitle>DICOM PS3.6 2026c - Data Dictionary</subtitle>
  <chapter>
    <table xml:id="table_X-1">
      <thead><tr><th><para xml:id="h1">Tag</para></th></tr></thead>
      <tbody>
        <tr>
          <td><para xml:id="p1"><emphasis role="italic">(0008,0001)</emphasis></para></td>
          <td><para xml:id="p2">Length&#x200B;To&#x200B;End</para></td>
          <td/>
          <td><para xml:id="p3">
              <olink targetdoc="PS3.4" targetptr="PS3.4"/> (2004)</para></td>
        </tr>
        <tr><td><para xml:id="p4">Second</para></td></tr>
      </tbody>
    </table>
    <table xml:id="table_X-2"><tbody><tr><td><para xml:id="p5">Other</para></td></tr></tbody></table>
  </chapter>
</book>"#;

    #[test]
    fn whitespace_and_zero_width_spaces_are_normalised() {
        assert_eq!(
            normalize("  Length\u{200B}To\u{200B}End \n "),
            "LengthToEnd"
        );
        assert_eq!(normalize("Gray\n     Lookup\tTable"), "Gray Lookup Table");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn the_subtitle_names_the_edition() {
        let doc = Document::parse(BOOK).unwrap();
        assert_eq!(
            subtitle(&doc).as_deref(),
            Some("DICOM PS3.6 2026c - Data Dictionary")
        );
    }

    #[test]
    fn a_table_is_read_as_body_rows_of_cells() {
        let doc = Document::parse(BOOK).unwrap();
        let rows = table_rows(&doc, "table_X-1").unwrap();
        assert_eq!(rows.len(), 2, "the header row is not a body row");
        let first = &rows[0];
        assert_eq!(first.len(), 4);
        assert_eq!(first[0].text, "(0008,0001)");
        assert_eq!(first[0].xml_id.as_deref(), Some("p1"));
        assert_eq!(first[1].text, "LengthToEnd");
        assert_eq!(first[2].text, "");
        assert_eq!(first[2].xml_id, None);
        assert_eq!(first[3].text, "(2004)");
        assert_eq!(rows[1][0].text, "Second");
    }

    #[test]
    fn a_missing_table_is_an_error() {
        let doc = Document::parse(BOOK).unwrap();
        assert!(table_rows(&doc, "table_Y-1").is_err());
    }

    /// A small PS3.3 in the shape of the real one: a spanned IE cell, an
    /// include with a Baseline CID, a value list, and a section with a
    /// subsection of its own.
    const PART: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<book xmlns="http://docbook.org/ns/docbook" xml:id="PS3.3">
<subtitle>DICOM PS3.3 2026c - Information Object Definitions</subtitle>
<chapter label="A" xml:id="chapter_A">
<section label="A.20" xml:id="sect_A.20"><title>RT Plan IOD</title>
<table label="A.20.3-1" xml:id="table_A.20.3-1"><caption>RT Plan IOD Modules</caption>
<thead><tr><th><para>IE</para></th><th><para>Module</para></th><th><para>Reference</para></th><th><para>Usage</para></th></tr></thead>
<tbody>
<tr><td rowspan="2"><para xml:id="ie_plan">Plan</para></td><td><para xml:id="m1">RT General Plan</para></td>
    <td><para><xref linkend="sect_C.8.8.9" xrefstyle="select: labelnumber"/></para></td><td><para>M</para></td></tr>
<tr><td><para xml:id="m2">RT Beams</para></td><td><para><xref linkend="sect_C.8.8.14" xrefstyle="select: labelnumber"/></para></td>
    <td><para>C - Required if <xref linkend="sect_C.8.8.14" xrefstyle="select: title"/> is wanted; see <xref linkend="table_PS3.3_C.8-50" xrefstyle="select: label quotedtitle"/>.</para></td></tr>
<tr><td><para>Equipment</para></td><td><para>General Equipment</para></td><td><para><xref linkend="sect_C.7.5.1"/></para></td><td><para>M</para></td></tr>
</tbody></table>
</section>
</chapter>
<chapter label="C" xml:id="chapter_C">
<section label="C.8.8.14" xml:id="sect_C.8.8.14"><title>RT Beams Module</title>
<table label="C.8-49" xml:id="table_C.8-49"><caption>Not An Attribute Table</caption>
<thead><tr><th><para>Value</para></th><th><para>Meaning</para></th></tr></thead><tbody/></table>
<table label=" C.8-50" xml:id="table_PS3.3_C.8-50"><caption>RT Beams Module Attributes</caption>
<thead><tr><th><para>Attribute Name</para></th><th><para>Tag</para></th><th><para>Type</para></th><th><para>Attribute Description</para></th></tr></thead>
<tbody>
<tr><td><para xml:id="beam_seq">Beam Sequence</para></td><td><para>(300A,00B0)</para></td><td><para>1</para></td><td><para>Beams.</para></td></tr>
<tr><td><para xml:id="beam_type">&gt;Beam Type</para></td><td><para>(300A,00C4)</para></td><td><para>1</para></td>
    <td><para xml:id="beam_type_d">Motion. See <xref linkend="sect_C.8.8.14.1" xrefstyle="select: label"/>.</para>
    <variablelist xml:id="vl1"><title>Enumerated Values:</title>
      <varlistentry><term>STATIC</term><listitem><para xml:id="v_static">Still.</para></listitem></varlistentry>
      <varlistentry><term>DYNAMIC</term><listitem><para/></listitem></varlistentry>
    </variablelist></td></tr>
<tr><td colspan="3"><para xml:id="inc"><emphasis role="italic">&gt; &gt;Include <xref linkend="table_8.8-1" xrefstyle="select: label quotedtitle"/></emphasis></para></td>
    <td><para>Baseline <olink targetdoc="PS3.16" targetptr="sect_CID_7480" xrefstyle="select: label"/> B.</para></td></tr>
</tbody></table>
<section label="C.8.8.14.1" xml:id="sect_C.8.8.14.1"><title>Beam Type</title>
<variablelist><title>Defined Terms:</title><varlistentry><term>INNER</term><listitem><para xml:id="v_inner"/></listitem></varlistentry></variablelist>
</section>
<variablelist><title>Enumerated Values:</title><varlistentry><term>OWN</term><listitem><para xml:id="v_own"/></listitem></varlistentry></variablelist>
</section>
</chapter>
<chapter label="8" xml:id="chapter_8">
<table label="8.8-1" xml:id="table_8.8-1"><caption>Code Sequence Macro Attributes</caption><tbody/></table>
</chapter>
</book>"#;

    fn part() -> Document<'static> {
        Document::parse(PART).unwrap()
    }

    #[test]
    fn the_index_finds_elements_by_xml_id() {
        let doc = part();
        let index = Index::new(&doc);
        assert_eq!(
            index.get("m2").map(|n| cell_text(&n)).as_deref(),
            Some("RT Beams")
        );
        assert!(index.get("nothing").is_none());
        assert!(index.table("table_A.20.3-1").is_ok());
        assert!(index.table("m2").is_err(), "a paragraph is not a table");
        assert!(index.table("table_Z-1").is_err());
    }

    #[test]
    fn a_table_has_a_label_title_and_headers() {
        let doc = part();
        let index = Index::new(&doc);
        let beams = index.table("table_PS3.3_C.8-50").unwrap();
        assert_eq!(table_label(&beams), "C.8-50", "the label, not the xml:id");
        assert_eq!(table_title(&beams), "RT Beams Module Attributes");
        assert_eq!(
            table_headers(&beams),
            ["Attribute Name", "Tag", "Type", "Attribute Description"]
        );
        let code = index.table("table_8.8-1").unwrap();
        assert_eq!(table_headers(&code), Vec::<String>::new());
        let unlabelled = Document::parse(
            r#"<book xmlns="http://docbook.org/ns/docbook"><table xml:id="table_X-2"/></book>"#,
        )
        .unwrap();
        let table = unlabelled.root_element().first_element_child().unwrap();
        assert_eq!(table_label(&table), "X-2");
    }

    #[test]
    fn a_cell_spanning_rows_is_carried_into_each() {
        let doc = part();
        let index = Index::new(&doc);
        let rows = body_rows(&index.table("table_A.20.3-1").unwrap());
        let texts: Vec<Vec<String>> = rows
            .iter()
            .map(|cells| cells.iter().map(|c| cell_text(c)).collect())
            .collect();
        assert_eq!(texts[0][..2], ["Plan", "RT General Plan"]);
        assert_eq!(texts[1][..2], ["Plan", "RT Beams"]);
        assert_eq!(texts[1].len(), 4);
        assert_eq!(texts[2][..2], ["Equipment", "General Equipment"]);
    }

    #[test]
    fn a_cell_spanning_columns_is_one_cell() {
        let doc = part();
        let index = Index::new(&doc);
        let rows = body_rows(&index.table("table_PS3.3_C.8-50").unwrap());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2].len(), 2);
    }

    #[test]
    fn rendering_puts_in_what_cross_references_name() {
        let doc = part();
        let index = Index::new(&doc);
        let usage = index.get("m2").unwrap().ancestors().nth(2).unwrap();
        let cells = body_rows(&index.table("table_A.20.3-1").unwrap());
        assert_eq!(usage.tag_name().name(), "tr");
        assert_eq!(
            render(&index, &cells[1][3]),
            "C - Required if RT Beams Module is wanted; see Table C.8-50 “RT Beams Module Attributes”."
        );
        assert_eq!(render(&index, &cells[1][2]), "C.8.8.14");
        assert_eq!(
            render(&index, &cells[2][2]),
            "sect_C.7.5.1",
            "a missing target gives its id"
        );
        assert_eq!(cell_text(&cells[1][3]), "C - Required if is wanted; see .");
        let include = index.get("inc").unwrap();
        assert_eq!(
            render(&index, &include),
            "> >Include Table 8.8-1 “Code Sequence Macro Attributes”"
        );
        let baseline = include
            .ancestors()
            .nth(2)
            .unwrap()
            .last_element_child()
            .unwrap();
        assert_eq!(render(&index, &baseline), "Baseline CID 7480 B.");
    }

    #[test]
    fn links_are_listed_in_document_order() {
        let doc = part();
        let index = Index::new(&doc);
        let cells = body_rows(&index.table("table_PS3.3_C.8-50").unwrap());
        assert_eq!(
            cell_links(&cells[1][3]),
            [Link::Xref("sect_C.8.8.14.1".into())]
        );
        assert_eq!(
            cell_links(&cells[2][1]),
            [Link::Olink("PS3.16".into(), "sect_CID_7480".into())]
        );
        assert_eq!(first_xml_id(&cells[1][3]).as_deref(), Some("beam_type_d"));
        assert_eq!(first_xml_id(&cells[2][1]), None);
    }

    #[test]
    fn nesting_counts_the_markers_and_ignores_spaces_between_them() {
        assert_eq!(nesting("Beam Sequence"), (0, "Beam Sequence"));
        assert_eq!(nesting(">Beam Type"), (1, "Beam Type"));
        assert_eq!(nesting("> > >Gantry Angle"), (3, "Gantry Angle"));
        assert_eq!(nesting(" >>Include Table"), (2, "Include Table"));
    }

    #[test]
    fn an_include_names_the_table_it_brings_in() {
        let doc = part();
        let index = Index::new(&doc);
        let cells = body_rows(&index.table("table_PS3.3_C.8-50").unwrap());
        assert_eq!(
            include_target(&cells[2][0]).unwrap().as_deref(),
            Some("table_8.8-1")
        );
        assert_eq!(include_target(&cells[0][0]).unwrap(), None);
        let free = Document::parse(
            r#"<td xmlns="http://docbook.org/ns/docbook"><para>&gt;Include one or more Functional Group Macros.</para></td>"#,
        )
        .unwrap();
        assert_eq!(include_target(&free.root_element()).unwrap(), None);
        let two = Document::parse(
            r#"<td xmlns="http://docbook.org/ns/docbook"><para>Include <xref linkend="table_A-1"/> or <xref linkend="table_A-2"/></para></td>"#,
        )
        .unwrap();
        assert!(include_target(&two.root_element()).is_err());
    }

    #[test]
    fn a_cell_names_its_first_context_group() {
        let doc = part();
        let index = Index::new(&doc);
        let cells = body_rows(&index.table("table_PS3.3_C.8-50").unwrap());
        assert_eq!(cid(&cells[2][1]).as_deref(), Some("7480"));
        assert_eq!(cid(&cells[1][3]), None);
        let other = Document::parse(
            r#"<td xmlns="http://docbook.org/ns/docbook"><para><olink targetdoc="PS3.16" targetptr="sect_TID_300"/> <olink targetdoc="PS3.16" targetptr="sect_CID_2"/><olink targetdoc="PS3.16" targetptr="sect_CID_3"/></para></td>"#,
        )
        .unwrap();
        assert_eq!(cid(&other.root_element()).as_deref(), Some("2"));
    }

    #[test]
    fn a_numbered_note_and_a_glossary_entry_render_as_the_standard_prints_them() {
        let doc = Document::parse(
            r#"<book xmlns="http://docbook.org/ns/docbook">
<para xml:id="p">See Note <xref linkend="note_1_2"/>. See <xref linkend="glossentry_RCS"/>.</para>
<note><orderedlist><listitem xml:id="note_1_1"><para>One.</para></listitem><listitem xml:id="note_1_2"><para>Two.</para></listitem></orderedlist></note>
<glossary><glossentry xml:id="glossentry_RCS"><glossterm>Reference Coordinate System</glossterm></glossentry></glossary>
</book>"#,
        )
        .unwrap();
        let index = Index::new(&doc);
        assert_eq!(
            render(&index, &index.get("p").unwrap()),
            "See Note 2. See Reference Coordinate System."
        );
    }

    #[test]
    fn a_cell_names_every_context_group_it_links_to_once() {
        let cell = Document::parse(
            r#"<td xmlns="http://docbook.org/ns/docbook"><para>See <olink targetdoc="PS3.16" targetptr="sect_CID_7151"/> and <olink targetdoc="PS3.16" targetptr="sect_TID_300"/>.</para><note><para><olink targetdoc="PS3.16" targetptr="sect_CID_7483"/> or <olink targetdoc="PS3.16" targetptr="sect_CID_7151"/>, not <olink targetdoc="PS3.3" targetptr="sect_CID_1"/>.</para></note></td>"#,
        )
        .unwrap();
        assert_eq!(cids(&cell.root_element()), ["7151", "7483"]);
        assert_eq!(cid(&cell.root_element()).as_deref(), Some("7151"));
        let none = Document::parse(r#"<td xmlns="http://docbook.org/ns/docbook"/>"#).unwrap();
        assert_eq!(cids(&none.root_element()), Vec::<String>::new());
    }

    #[test]
    fn an_include_row_of_ps3_16_names_its_group_by_xref_or_olink() {
        let link = |xml: &str| {
            let text = format!(
                r#"<td xmlns="http://docbook.org/ns/docbook"><para><emphasis role="italic">Include {xml}</emphasis></para></td>"#
            );
            let doc = Document::parse(&text).unwrap();
            cid_link(&doc.root_element())
        };
        assert_eq!(
            link(r#"<xref linkend="sect_CID_9511" xrefstyle="select: labelnumber quotedtitle nopage"/>"#)
                .as_deref(),
            Some("9511")
        );
        assert_eq!(
            link(r#"<olink targetdoc="PS3.16" targetptr="sect_CID_9512"/>"#).as_deref(),
            Some("9512")
        );
        assert_eq!(link(r#"<xref linkend="sect_TID_300"/>"#), None);
        assert_eq!(link(r#"<xref linkend="sect_CID_"/>"#), None);
        assert_eq!(
            link(r#"<olink targetdoc="PS3.3" targetptr="sect_CID_9"/>"#),
            None
        );
    }

    #[test]
    fn blocks_keep_paragraphs_list_items_value_lists_and_notes() {
        let doc = Document::parse(
            r#"<book xmlns="http://docbook.org/ns/docbook">
<section label="C.8.8.14.6" xml:id="sect_C.8.8.14.6"><title>Angles</title></section>
<td>
  <para xml:id="d1">Gantry   angle of
     radiation source. See <xref linkend="sect_C.8.8.14.6" xrefstyle="select: label"/>.</para>
  <para/>
  <para>Before<itemizedlist><listitem><para>one</para></listitem><listitem><para>two</para><para>more</para></listitem></itemizedlist>after.</para>
  <orderedlist><listitem><para>first</para></listitem><listitem><para>second</para></listitem></orderedlist>
  <variablelist><title>Enumerated Values:</title>
    <varlistentry><term>CW</term><listitem><para>clockwise</para></listitem></varlistentry>
    <varlistentry><term>NONE</term><listitem><para/></listitem></varlistentry>
  </variablelist>
  <note><para>Codes from <olink targetdoc="PS3.16" targetptr="sect_CID_7151"/>.</para>
    <orderedlist><listitem><para>A note item.</para></listitem></orderedlist></note>
  <note><title>Warning</title><para>Mind m<superscript>2</superscript>.</para></note>
</td>
</book>"#,
        )
        .unwrap();
        let index = Index::new(&doc);
        let cell = doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name((DOCBOOK_NS, "td")))
            .unwrap();
        assert_eq!(
            render_blocks(&index, &cell),
            [
                "Gantry angle of radiation source. See Section C.8.8.14.6.",
                "Before",
                "- one",
                "- two",
                "more",
                "after.",
                "1. first",
                "2. second",
                "Enumerated Values:",
                "CW: clockwise",
                "NONE",
                "Note",
                "Codes from CID 7151.",
                "1. A note item.",
                "Warning",
                "Mind m2.",
            ]
        );
        let empty = Document::parse(
            r#"<td xmlns="http://docbook.org/ns/docbook"><para xml:id="x"> </para></td>"#,
        )
        .unwrap();
        assert_eq!(
            render_blocks(&Index::new(&empty), &empty.root_element()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn variable_lists_give_their_title_terms_and_entry_ids() {
        let doc = part();
        let index = Index::new(&doc);
        let cells = body_rows(&index.table("table_PS3.3_C.8-50").unwrap());
        let lists = variable_lists(&cells[1][3], false);
        assert_eq!(
            lists,
            [VariableList {
                title: "Enumerated Values:".into(),
                entries: vec![
                    ("STATIC".into(), Some("v_static".into())),
                    ("DYNAMIC".into(), Some("vl1".into())),
                ],
            }],
            "an entry without an xml:id takes the list's"
        );
    }

    #[test]
    fn a_section_s_own_lists_leave_out_its_subsections() {
        let doc = part();
        let index = Index::new(&doc);
        let section = index.get("sect_C.8.8.14").unwrap();
        let own = variable_lists(&section, true);
        let terms: Vec<&str> = own
            .iter()
            .flat_map(|l| l.entries.iter().map(|(t, _)| t.as_str()))
            .collect();
        assert_eq!(terms, ["OWN"]);
        assert_eq!(variable_lists(&section, false).len(), 3);
    }

    #[test]
    fn a_section_resolves_to_its_first_table_of_a_kind() {
        let doc = part();
        let index = Index::new(&doc);
        let is_attributes =
            |t: &Node| table_headers(t).first().map(String::as_str) == Some("Attribute Name");
        let table = resolve_section(&index, "sect_C.8.8.14", is_attributes).unwrap();
        assert_eq!(
            table_label(&table),
            "C.8-50",
            "C.8-49 comes first but is not wanted"
        );
        let error = resolve_section(&index, "sect_C.8.8.14.1", is_attributes).unwrap_err();
        assert!(error.contains("no table"), "{error}");
        assert!(resolve_section(&index, "sect_Q.1", is_attributes).is_err());
    }
}
