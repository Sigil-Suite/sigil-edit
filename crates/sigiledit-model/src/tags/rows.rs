// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tag tree's rows as drawn (requirements 3.1, 3.2 and 3.4).
//!
//! - File Meta Information first, then the body, each in the order the
//!   file holds its elements, repeated tags included.
//! - An open sequence lists its items beneath it, *Item 1*, *Item 2*, …,
//!   and an open item its elements. Nothing is open at first.
//! - Standard elements take their name, keyword and VM from the bundled
//!   dictionary. A private data element shows its Private Creator, and takes
//!   its name, keyword and VM from a loaded private dictionary when one
//!   names it; an implicit-VR or UN element also takes the dictionary's VR.
//!
//! Only the rows of open sequences and items are listed, so a UI drawing
//! these rows in a virtualized list builds the rows on screen and no more.
//!
//! [`mark_pending`] adds, to each row whose element has a pending edit, the
//! value it had on disk, and whether the new one was written against a
//! warning; [`mark_deleted`] lists the elements pending commands deleted,
//! where they were; [`mark_issues`] gives each row the compliance warning
//! of its element (13.2), and lists the required attributes the file lacks,
//! where they would be; [`mark_inside`], which it calls, gives each closed
//! sequence and item the number of warnings below it, at any depth, so a
//! warning can be followed down to its element.

use sigiledit_dicom::{DataSet, DicomFile, Element, HeaderForm, Value, Vr};

use super::path::Level;
use super::path::{NodePath, Part, TagExpansion, element_at, part_of};
use super::private_dict::PrivateDictionaries;
use super::value::{DASH, ValueContext, ValueContexts, ValueKind, value_text};
use crate::commands::DELETED;
use crate::compliance::{Finding, Place, Results};
use crate::edits::EditSource;
use crate::workspace::{FileId, Workspace};

/// The Value cell of a required attribute the file lacks.
pub const MISSING: &str = "(missing)";

/// A compliance warning on a row: at the right of its Value cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowIssue {
    /// The short label: the first finding's, such as *VR* or *Missing*.
    pub label: String,
    /// Every finding's rule and source, a line each.
    pub tooltip: String,
}

impl RowIssue {
    /// The warning of `findings`; `None` without one.
    pub fn of(findings: &[&Finding]) -> Option<Self> {
        let first = findings.first()?;
        Some(RowIssue {
            label: first.label.clone(),
            tooltip: findings
                .iter()
                .map(|f| f.message.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        })
    }
}

/// The name and keyword of a private data element no dictionary names.
pub const PRIVATE: &str = "Private";

/// The creator column of a private data element whose block has no
/// reservation.
pub const NO_CREATOR: &str = "(no Private Creator)";

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TagRowKind {
    /// An element that is not a sequence.
    Element,
    /// A sequence.
    Sequence,
    /// An item of a sequence.
    Item,
}

/// One row of the tag tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagRow {
    /// What the row is.
    pub kind: TagRowKind,
    /// How deep it is: 0 for a top-level element, 1 for its items, 2 for
    /// their elements.
    pub depth: usize,
    /// Where it is in the file.
    pub path: NodePath,
    /// The tag, `(gggg,eeee)`; empty for an item.
    pub tag: String,
    /// The dictionary name; `Item N` for an item.
    pub name: String,
    /// The keyword; `Item N` for an item.
    pub keyword: String,
    /// For a private data element, its Private Creator; otherwise empty.
    pub creator: String,
    /// The VR shown; empty for an item.
    pub vr: String,
    /// The VM; empty for an item.
    pub vm: String,
    /// The Length cell; empty for an item.
    pub length: String,
    /// The Value cell; empty for an item.
    pub value: String,
    /// How the Value cell is drawn.
    pub value_kind: ValueKind,
    /// Whether the row has a caret: a sequence with items, or an item with
    /// elements.
    pub has_caret: bool,
    /// Whether the sequence or item is open.
    pub open: bool,
    /// For an element with a pending edit, its Value cell as the file is on
    /// disk; set by [`mark_pending`]. `None` otherwise.
    pub old_value: Option<String>,
    /// Whether the pending edit was written against a warning (8.4): the new
    /// value is shown in red. Set by [`mark_pending`].
    pub overridden: bool,
    /// Whether the row is an element a pending command deleted, listed by
    /// [`mark_deleted`] where it was. Its `path` resolves to nothing in the
    /// file, so it never addresses an element.
    pub deleted: bool,
    /// The compliance warning on the element, set by [`mark_issues`].
    pub issue: Option<RowIssue>,
    /// Whether the row is a required attribute the file lacks, listed by
    /// [`mark_issues`] where it would be. Like a deleted row's, its `path`
    /// resolves to nothing in the file.
    pub missing: bool,
    /// For a closed sequence or item, the number of compliance warnings
    /// below it, at any depth, set by [`mark_inside`]; 0 otherwise, and
    /// once it is open, as they are then listed.
    pub inside: usize,
}

/// The rows of `file` with the sequences and items `expansion` opens, named
/// with `dictionaries` where they name private elements.
pub fn rows(
    file: &DicomFile,
    expansion: &TagExpansion,
    dictionaries: &PrivateDictionaries,
) -> Vec<TagRow> {
    let mut out = Vec::new();
    let contexts = ValueContexts::of(file);
    for part in [Part::Meta, Part::Body] {
        let mut walk = Walk {
            expansion,
            dictionaries,
            top: contexts.get(part, false),
            nested: contexts.get(part, true),
            out: &mut out,
        };
        walk.data_set(part_of(file, part), part, None);
    }
    out
}

struct Walk<'a> {
    expansion: &'a TagExpansion,
    dictionaries: &'a PrivateDictionaries,
    top: &'a ValueContext,
    nested: &'a ValueContext,
    out: &'a mut Vec<TagRow>,
}

impl Walk<'_> {
    /// The rows of `data_set`: the top level of `part` when `item` is
    /// `None`, and otherwise that item's elements.
    fn data_set(&mut self, data_set: &DataSet, part: Part, item: Option<&NodePath>) {
        for (index, element) in data_set.elements.iter().enumerate() {
            let path = match item {
                None => NodePath::top(part, index, element.tag),
                Some(item) => item.element_at(index, element.tag).expect("an item path"),
            };
            let cx = if item.is_none() {
                self.top
            } else {
                self.nested
            };
            let row = element_row(element, path.clone(), cx, self.dictionaries, self.expansion);
            let open = row.open;
            self.out.push(row);
            let Value::Sequence(sequence) = &element.value else {
                continue;
            };
            if !open {
                continue;
            }
            for (item_index, item) in sequence.items.iter().enumerate() {
                let item_path = path.item_at(item_index).expect("an element path");
                let label = format!("Item {}", item_index + 1);
                let has_caret = !item.data_set.elements.is_empty();
                let open = has_caret && self.expansion.is_open(&item_path);
                self.out.push(TagRow {
                    kind: TagRowKind::Item,
                    depth: item_path.depth(),
                    path: item_path.clone(),
                    tag: String::new(),
                    name: label.clone(),
                    keyword: label,
                    creator: String::new(),
                    vr: String::new(),
                    vm: String::new(),
                    length: String::new(),
                    value: String::new(),
                    value_kind: ValueKind::Plain,
                    has_caret,
                    open,
                    old_value: None,
                    overridden: false,
                    deleted: false,
                    issue: None,
                    missing: false,
                    inside: 0,
                });
                if open {
                    self.data_set(&item.data_set, part, Some(&item_path));
                }
            }
        }
    }
}

/// `tag` written `(gggg,eeee)`.
pub fn tag_text(tag: u32) -> String {
    format!("({:04X},{:04X})", tag >> 16, tag & 0xFFFF)
}

/// What the dictionaries say of an element: name, keyword, VM, and for a
/// private element named by a private dictionary, its VR.
pub(crate) struct Naming {
    pub(crate) name: String,
    pub(crate) keyword: String,
    pub(crate) vm: String,
    pub(crate) creator: String,
    pub(crate) vr: Option<String>,
}

/// How the tag tree names `element`: from the bundled dictionary, or for a
/// private data element, from `dictionaries`.
pub(crate) fn naming(element: &Element, dictionaries: &PrivateDictionaries) -> Naming {
    let tag = element.tag;
    let (group, number) = (tag >> 16, tag & 0xFFFF);
    let fixed = |name: &str, keyword: &str, vm: &str| Naming {
        name: name.to_owned(),
        keyword: keyword.to_owned(),
        vm: vm.to_owned(),
        creator: String::new(),
        vr: None,
    };
    if group % 2 == 1 {
        return match number {
            0x0000 => fixed("Private Group Length", "PrivateGroupLength", "1"),
            0x0010..=0x00FF => fixed("Private Creator", "PrivateCreator", "1"),
            _ => {
                let entry = element
                    .private_creator
                    .as_deref()
                    .and_then(|creator| dictionaries.lookup(creator, tag));
                let creator = element
                    .private_creator
                    .clone()
                    .unwrap_or_else(|| NO_CREATOR.to_owned());
                match entry {
                    Some(entry) => Naming {
                        name: entry.name.clone(),
                        keyword: if entry.keyword.is_empty() {
                            entry.name.clone()
                        } else {
                            entry.keyword.clone()
                        },
                        vm: if entry.vm.is_empty() {
                            DASH.to_owned()
                        } else {
                            entry.vm.clone()
                        },
                        creator,
                        vr: Some(entry.vr.clone()),
                    },
                    None => Naming {
                        creator,
                        ..fixed(PRIVATE, PRIVATE, DASH)
                    },
                }
            }
        };
    }
    match sigiledit_standard::element(tag) {
        Some(entry) if !entry.name.is_empty() => Naming {
            name: entry.name.clone(),
            keyword: if entry.keyword.is_empty() {
                entry.name.clone()
            } else {
                entry.keyword.clone()
            },
            vm: if entry.vm.is_empty() {
                DASH.to_owned()
            } else {
                entry.vm.clone()
            },
            creator: String::new(),
            vr: None,
        },
        _ if number == 0 => fixed("Group Length", "GroupLength", "1"),
        _ => fixed("Unknown", "Unknown", DASH),
    }
}

/// The VR as written, or as hex bytes when it is not letters.
fn vr_text(vr: Vr) -> String {
    match vr.as_str() {
        Some(text) => text.to_owned(),
        None => format!("{:02X}{:02X}", vr.0[0], vr.0[1]),
    }
}

/// The VR the tag tree shows for `element`: the file's explicit VR wins;
/// the private dictionary's VR, in `naming`, is used where the file has none
/// of its own: implicit VR, or UN.
pub(crate) fn shown_vr(element: &Element, naming: &Naming) -> String {
    match &naming.vr {
        Some(dictionary_vr) if element.form == HeaderForm::Implicit || element.vr == Vr::UN => {
            dictionary_vr.clone()
        }
        _ => vr_text(element.vr),
    }
}

fn element_row(
    element: &Element,
    path: NodePath,
    cx: &ValueContext,
    dictionaries: &PrivateDictionaries,
    expansion: &TagExpansion,
) -> TagRow {
    let naming = naming(element, dictionaries);
    let vr = shown_vr(element, &naming);
    let value = value_text(element, &vr, cx);
    let (kind, has_caret) = match value.items {
        Some(items) => (TagRowKind::Sequence, items > 0),
        None => (TagRowKind::Element, false),
    };
    let open = has_caret && expansion.is_open(&path);
    TagRow {
        kind,
        depth: path.depth(),
        tag: tag_text(element.tag),
        path,
        name: naming.name,
        keyword: naming.keyword,
        creator: naming.creator,
        vr,
        vm: naming.vm,
        length: value.length,
        value: value.value,
        value_kind: value.kind,
        has_caret,
        open,
        old_value: None,
        overridden: false,
        deleted: false,
        issue: None,
        missing: false,
        inside: 0,
    }
}

/// Marks the rows of the open file `file` whose element has a pending edit
/// in `workspace` (requirement 4.3): each gets the Value cell its element
/// shows in the file as on disk, so the row reads *old → new*, or *(absent)
/// → new* for an element a pending command added. Other rows are left with
/// none.
pub fn mark_pending(rows: &mut [TagRow], file: FileId, workspace: &Workspace) {
    let (Some(open), Some(original)) = (workspace.get(file), workspace.original_file(file)) else {
        return;
    };
    let dictionaries = workspace.private_dictionaries();
    let contexts = ValueContexts::of(original);
    for row in rows {
        if row.kind == TagRowKind::Item {
            continue;
        }
        let Some(path) = row.path.element_path(&open.file) else {
            continue;
        };
        if !workspace.is_pending(file, &path) {
            continue;
        }
        row.overridden = workspace.is_overridden(file, &path);
        // An element a pending command added was not on disk.
        let Some(element) = element_at(original, &path) else {
            row.old_value = Some(crate::diff::ABSENT.to_owned());
            continue;
        };
        let vr = shown_vr(element, &naming(element, dictionaries));
        let cx = contexts.get(row.path.part, row.path.levels.len() > 1);
        row.old_value = Some(value_text(element, &vr, cx).value);
    }
}

/// The element index a deleted row's path ends with: no data set has an
/// element there, so the path resolves to nothing.
const DELETED_INDEX: usize = usize::MAX;

/// Lists, among `rows` of the open file `file`, each element a pending
/// command of `workspace` deleted (4.1), where it was: in tag order among the
/// rows of its data set, after the rows beneath the sibling before it. Only
/// where that data set is listed: the top level of its part, or an open item
/// whose row is listed. Each such row reads *old → (deleted)* and is marked
/// [`TagRow::deleted`]; its path ends with an index no element has, so it
/// never addresses one, and it has no caret.
///
/// The rows are the unfiltered tree's: the *Search tags* filter lists no
/// deleted rows.
pub fn mark_deleted(rows: &mut Vec<TagRow>, file: FileId, workspace: &Workspace) {
    let Some(open) = workspace.get(file) else {
        return;
    };
    let removals = workspace.pending_removals(file);
    if removals.is_empty() {
        return;
    }
    let contexts = ValueContexts::of(&open.file);
    let dictionaries = workspace.private_dictionaries();
    for (path, element) in removals {
        let part = if path.steps.is_empty() && path.tag >> 16 == 0x0002 {
            Part::Meta
        } else {
            Part::Body
        };
        // The item the element was in, as the rows name it, while it is
        // still in the file.
        let mut item: Option<NodePath> = None;
        let mut data_set = part_of(&open.file, part);
        let mut found = true;
        for step in &path.steps {
            let Some(index) = data_set
                .elements
                .iter()
                .position(|e| e.tag == step.sequence)
            else {
                found = false;
                break;
            };
            let level = Level {
                element: index,
                tag: step.sequence,
                item: Some(step.item),
            };
            item = Some(match item {
                None => NodePath {
                    part,
                    levels: vec![level],
                },
                Some(mut outer) => {
                    outer.levels.push(level);
                    outer
                }
            });
            match &data_set.elements[index].value {
                Value::Sequence(sequence) if step.item < sequence.items.len() => {
                    data_set = &sequence.items[step.item].data_set;
                }
                _ => {
                    found = false;
                    break;
                }
            }
        }
        if !found {
            continue;
        }
        // Where the data set's rows are: after its open item's row, or the
        // rows of the part.
        let (start, depth) = match &item {
            Some(item) => match rows.iter().position(|row| row.path == *item) {
                Some(at) if rows[at].open => (at + 1, rows[at].depth + 1),
                _ => continue,
            },
            None => (
                rows.iter()
                    .position(|row| row.path.part == part)
                    .unwrap_or(match part {
                        Part::Meta => 0,
                        Part::Body => rows.len(),
                    }),
                0,
            ),
        };
        let end = rows[start..]
            .iter()
            .position(|row| row.depth < depth || row.path.part != part)
            .map_or(rows.len(), |at| start + at);
        let at = rows[start..end]
            .iter()
            .position(|row| {
                row.depth == depth
                    && row
                        .path
                        .levels
                        .last()
                        .is_some_and(|level| level.tag > element.tag)
            })
            .map_or(end, |at| start + at);
        let node = match &item {
            Some(item) => item
                .element_at(DELETED_INDEX, element.tag)
                .expect("an item path"),
            None => NodePath::top(part, DELETED_INDEX, element.tag),
        };
        let cx = contexts.get(part, item.is_some());
        let mut row = element_row(&element, node, cx, dictionaries, &TagExpansion::new());
        row.old_value = Some(row.value.clone());
        row.value = DELETED.to_owned();
        row.value_kind = ValueKind::Plain;
        row.has_caret = false;
        row.open = false;
        row.deleted = true;
        rows.insert(at, row);
    }
}

/// The element index a missing row's path ends with: no data set has an
/// element there, so the path resolves to nothing.
pub const MISSING_INDEX: usize = usize::MAX - 1;

/// Where among `rows` the rows of the data set `item` (the top level of
/// `part` when `None`) go, and their depth: after the open item's row, or
/// the rows of the part. `None` when the item's row is not listed or not
/// open.
fn data_set_rows(
    rows: &[TagRow],
    part: Part,
    item: Option<&NodePath>,
) -> Option<(usize, usize, usize)> {
    let (start, depth) = match item {
        Some(item) => match rows.iter().position(|row| row.path == *item) {
            Some(at) if rows[at].open => (at + 1, rows[at].depth + 1),
            _ => return None,
        },
        None => (
            rows.iter()
                .position(|row| row.path.part == part)
                .unwrap_or(match part {
                    Part::Meta => 0,
                    Part::Body => rows.len(),
                }),
            0,
        ),
    };
    let end = rows[start..]
        .iter()
        .position(|row| row.depth < depth || row.path.part != part)
        .map_or(rows.len(), |at| start + at);
    Some((start, end, depth))
}

/// Gives each of `rows` of the open file `file` whose element has a
/// compliance finding in `results` its warning, and lists each required
/// attribute `results` finds the file lacks, where it would be: in tag
/// order among the rows of its data set, only where that data set is
/// listed (the body's top level, or an open item whose row is listed). Such
/// a row reads *(missing)*, takes its VR and VM from the dictionary, is
/// marked [`TagRow::missing`] with the warning *Missing*, and its path ends
/// with [`MISSING_INDEX`], so it never addresses an element.
///
/// Each closed sequence and item gets the number of warnings below it
/// ([`mark_inside`]).
///
/// The rows are the unfiltered tree's: the *Search tags* filter lists no
/// missing rows.
pub fn mark_issues(rows: &mut Vec<TagRow>, file: FileId, results: &Results) {
    mark_inside(rows, file, results);
    for row in rows.iter_mut() {
        if row.kind == TagRowKind::Item || row.deleted || row.missing {
            continue;
        }
        row.issue = RowIssue::of(&results.findings_at(file, &row.path));
    }
    for finding in results.missing_in(file) {
        let Place::Missing { target, tag } = &finding.place else {
            continue;
        };
        let tag = *tag;
        let Some((start, end, depth)) = data_set_rows(rows, Part::Body, target.item.as_ref())
        else {
            continue;
        };
        let node = match &target.item {
            Some(item) => match item.element_at(MISSING_INDEX, tag) {
                Some(node) => node,
                None => continue,
            },
            None => NodePath::top(Part::Body, MISSING_INDEX, tag),
        };
        // Two findings of one missing attribute give one row.
        if let Some(row) = rows[start..end].iter_mut().find(|row| row.path == node) {
            if let Some(issue) = &mut row.issue {
                issue.tooltip.push('\n');
                issue.tooltip.push_str(&finding.message);
            }
            continue;
        }
        let at = rows[start..end]
            .iter()
            .position(|row| {
                row.depth == depth && row.path.levels.last().is_some_and(|level| level.tag > tag)
            })
            .map_or(end, |at| start + at);
        let entry = sigiledit_standard::element(tag);
        let (name, keyword) = match entry {
            Some(entry) => (
                entry.name.clone(),
                if entry.keyword.is_empty() {
                    entry.name.clone()
                } else {
                    entry.keyword.clone()
                },
            ),
            None => ("Unknown".to_owned(), "Unknown".to_owned()),
        };
        rows.insert(
            at,
            TagRow {
                kind: TagRowKind::Element,
                depth: node.depth(),
                path: node,
                tag: tag_text(tag),
                name,
                keyword,
                creator: String::new(),
                vr: entry
                    .and_then(|entry| entry.vr.first().cloned())
                    .unwrap_or_default(),
                vm: entry.map(|entry| entry.vm.clone()).unwrap_or_default(),
                length: DASH.to_owned(),
                value: MISSING.to_owned(),
                value_kind: ValueKind::Empty,
                has_caret: false,
                open: false,
                old_value: None,
                overridden: false,
                deleted: false,
                issue: Some(RowIssue {
                    label: finding.label.clone(),
                    tooltip: finding.message.clone(),
                }),
                missing: true,
                inside: 0,
            },
        );
    }
}

/// Gives each closed sequence and item of `rows` of the open file `file`
/// the number of findings in `results` below it, at any depth
/// ([`Results::findings_inside`]), and every other row 0: an open one's
/// warnings are listed beneath it. A deleted row has none. The filter's
/// rows take it too, from `results` rather than the rows it lists, as it
/// lists a matching sequence closed and without its items.
pub fn mark_inside(rows: &mut [TagRow], file: FileId, results: &Results) {
    for row in rows.iter_mut() {
        let closed = matches!(row.kind, TagRowKind::Sequence | TagRowKind::Item) && !row.open;
        row.inside = if closed && !row.deleted && !row.missing {
            results.findings_inside(file, &row.path)
        } else {
            0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::{file, sq, text};
    use crate::tags::private_dict::PrivateDictionary;

    fn labels(rows: &[TagRow]) -> Vec<(usize, String)> {
        rows.iter()
            .map(|row| {
                let label = if row.tag.is_empty() {
                    row.name.clone()
                } else {
                    row.tag.clone()
                };
                (row.depth, label)
            })
            .collect()
    }

    fn row<'a>(rows: &'a [TagRow], tag: &str) -> &'a TagRow {
        rows.iter().find(|row| row.tag == tag).unwrap()
    }

    fn top_level() -> Vec<(usize, String)> {
        [
            "(0002,0010)",
            "(0008,0005)",
            "(0010,0010)",
            "(0010,0010)",
            "(300A,00B0)",
        ]
        .iter()
        .map(|tag| (0, tag.to_string()))
        .collect()
    }

    #[test]
    fn meta_comes_first_then_the_body_in_file_order_collapsed() {
        let file = file();
        let rows = rows(&file, &TagExpansion::new(), &PrivateDictionaries::new());
        assert_eq!(labels(&rows), top_level());
        let beams = &rows[4];
        assert_eq!(beams.kind, TagRowKind::Sequence);
        assert!(beams.has_caret && !beams.open);
        assert_eq!(
            (beams.value.as_str(), beams.length.as_str()),
            ("2 items", "undef.")
        );
        let name = &rows[2];
        assert_eq!(
            (
                name.name.as_str(),
                name.keyword.as_str(),
                name.vr.as_str(),
                name.vm.as_str(),
                name.value.as_str(),
                name.length.as_str()
            ),
            ("Patient's Name", "PatientName", "PN", "1", "A^B", "4")
        );
        assert_eq!(rows[0].name, "Transfer Syntax UID");
    }

    #[test]
    fn toggling_opens_one_sequence_or_item() {
        let file = file();
        let dictionaries = PrivateDictionaries::new();
        let mut expansion = TagExpansion::new();
        let beams = NodePath::top(Part::Body, 3, 0x300A_00B0);
        expansion.toggle(&beams);
        let open = rows(&file, &expansion, &dictionaries);
        assert_eq!(
            labels(&open)[4..],
            [
                (0, "(300A,00B0)".to_owned()),
                (1, "Item 1".to_owned()),
                (1, "Item 2".to_owned()),
            ]
        );
        assert!(open[4].open);
        assert_eq!(open[5].kind, TagRowKind::Item);
        assert!(open[5].has_caret && !open[5].open);
        assert_eq!(open[5].vr, "");

        expansion.toggle(&open[5].path);
        let item_open = rows(&file, &expansion, &dictionaries);
        assert_eq!(
            labels(&item_open)[5..],
            [
                (1, "Item 1".to_owned()),
                (2, "(300A,00C0)".to_owned()),
                (2, "(300A,0111)".to_owned()),
                (1, "Item 2".to_owned()),
            ]
        );
        // Closing the sequence hides its items; the item stays open beneath.
        expansion.toggle(&beams);
        assert_eq!(labels(&rows(&file, &expansion, &dictionaries)), top_level());
    }

    #[test]
    fn expand_all_shows_everything_and_collapse_all_only_the_top() {
        let file = file();
        let dictionaries = PrivateDictionaries::new();
        let mut expansion = TagExpansion::new();
        expansion.expand_all(&file);
        let all = rows(&file, &expansion, &dictionaries);
        assert_eq!(
            labels(&all)[4..],
            [
                (0, "(300A,00B0)".to_owned()),
                (1, "Item 1".to_owned()),
                (2, "(300A,00C0)".to_owned()),
                (2, "(300A,0111)".to_owned()),
                (3, "Item 1".to_owned()),
                (4, "(300A,011E)".to_owned()),
                (1, "Item 2".to_owned()),
                (2, "(300A,00C0)".to_owned()),
            ]
        );
        assert!(all.iter().filter(|r| r.has_caret).all(|r| r.open));
        expansion.collapse_all();
        assert_eq!(labels(&rows(&file, &expansion, &dictionaries)), top_level());
    }

    fn private_file() -> DicomFile {
        let mut file = file();
        let creator = |mut element: Element| {
            element.private_creator = Some("ACME RT 1.0".to_owned());
            element
        };
        let mut implicit = creator(text(0x0029_1003, b"UN", b"LEFT"));
        implicit.form = HeaderForm::Implicit;
        file.body.elements = vec![
            text(0x0029_0010, b"LO", b"ACME RT 1.0 "),
            creator(text(0x0029_1001, b"LO", b"PELVIS")),
            creator(text(0x0029_1002, b"SH", b"1.5 ")),
            implicit,
            creator(sq(0x0029_1010, vec![vec![]])),
            text(0x0031_1001, b"LO", b"ORPHAN"),
        ];
        file
    }

    fn acme() -> PrivateDictionaries {
        let mut dictionaries = PrivateDictionaries::new();
        dictionaries.add(
            PrivateDictionary::parse(
                b"creator,tag,vr,vm,name,keyword\n\
                ACME RT 1.0,\"0029,xx01\",LO,1,Acme Site Name,AcmeSiteName\n\
                ACME RT 1.0,\"0029,xx02\",DS,1,Acme Dose Scale,AcmeDoseScale\n\
                ACME RT 1.0,\"0029,xx03\",LO,1,Acme Laterality,\n",
            )
            .unwrap(),
        );
        dictionaries
    }

    #[test]
    fn private_elements_show_their_creator_and_are_named_by_a_dictionary() {
        let file = private_file();
        let plain = rows(&file, &TagExpansion::new(), &PrivateDictionaries::new());
        let reservation = row(&plain, "(0029,0010)");
        assert_eq!(
            (reservation.name.as_str(), reservation.creator.as_str()),
            ("Private Creator", "")
        );
        let site = row(&plain, "(0029,1001)");
        assert_eq!(
            (
                site.name.as_str(),
                site.keyword.as_str(),
                site.vm.as_str(),
                site.creator.as_str()
            ),
            (PRIVATE, PRIVATE, DASH, "ACME RT 1.0")
        );
        assert_eq!(row(&plain, "(0029,1010)").creator, "ACME RT 1.0");
        assert_eq!(row(&plain, "(0031,1001)").creator, NO_CREATOR);
        // Unnamed, the UN element shows its bytes.
        assert_eq!(row(&plain, "(0029,1003)").value, "4C\\45\\46\\54");

        let named = rows(&file, &TagExpansion::new(), &acme());
        let site = row(&named, "(0029,1001)");
        assert_eq!(
            (site.name.as_str(), site.keyword.as_str(), site.vr.as_str()),
            ("Acme Site Name", "AcmeSiteName", "LO")
        );
        // The file's explicit VR wins over the dictionary's.
        let scale = row(&named, "(0029,1002)");
        assert_eq!(
            (scale.name.as_str(), scale.vr.as_str()),
            ("Acme Dose Scale", "SH")
        );
        // An implicit element takes the dictionary's VR, and its value is
        // read as that VR. No keyword: the name stands in.
        let side = row(&named, "(0029,1003)");
        assert_eq!(
            (side.vr.as_str(), side.value.as_str(), side.keyword.as_str()),
            ("LO", "LEFT", "Acme Laterality")
        );
        // Not in the dictionary.
        assert_eq!(row(&named, "(0029,1010)").name, PRIVATE);
    }

    #[test]
    fn unknown_and_group_length_tags_have_names() {
        let mut file = file();
        file.body.elements = vec![
            text(0x0008_0000, b"UL", &[4, 0, 0, 0]),
            text(0x0008_FFF0, b"LO", b"X "),
        ];
        let rows = rows(&file, &TagExpansion::new(), &PrivateDictionaries::new());
        assert_eq!(row(&rows, "(0008,0000)").value, "4");
        assert_ne!(row(&rows, "(0008,0000)").name, "Unknown");
        let unknown = row(&rows, "(0008,FFF0)");
        assert_eq!(
            (unknown.name.as_str(), unknown.vm.as_str()),
            ("Unknown", DASH)
        );
    }

    #[test]
    fn mark_pending_gives_the_old_value_to_edited_rows_only() {
        use crate::commands::{CommandKind, Edit, Source};
        use sigiledit_dicom::{ElementPath, PathStep};
        let mut workspace = Workspace::new();
        workspace.add(crate::open::LoadBatch {
            loaded: vec![crate::open::Loaded {
                location: crate::Location::Disk("/p/a.dcm".into()),
                file: file(),
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        let id = FileId(0);
        let mut expansion = TagExpansion::new();
        expansion.expand_all(&workspace.get(id).unwrap().file);
        let listed = |workspace: &Workspace| {
            let mut rows = rows(
                &workspace.get(id).unwrap().file,
                &expansion,
                &PrivateDictionaries::new(),
            );
            mark_pending(&mut rows, id, workspace);
            rows
        };
        assert!(listed(&workspace).iter().all(|row| row.old_value.is_none()));

        let angle = ElementPath::nested(
            vec![
                PathStep {
                    sequence: 0x300A_00B0,
                    item: 0,
                },
                PathStep {
                    sequence: 0x300A_0111,
                    item: 0,
                },
            ],
            0x300A_011E,
        );
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(id, angle, "191.0")],
                Source::User,
            )
            .unwrap();
        let rows = listed(&workspace);
        let marked: Vec<(&str, &str, Option<&str>)> = rows
            .iter()
            .filter(|row| row.old_value.is_some())
            .map(|row| {
                (
                    row.tag.as_str(),
                    row.value.as_str(),
                    row.old_value.as_deref(),
                )
            })
            .collect();
        assert_eq!(marked, [("(300A,011E)", "191.0", Some("181.0"))]);
        assert!(rows.iter().all(|row| !row.overridden));

        workspace.discard();
        assert!(listed(&workspace).iter().all(|row| row.old_value.is_none()));
    }

    fn one_file(file: DicomFile) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(crate::open::LoadBatch {
            loaded: vec![crate::open::Loaded {
                location: crate::Location::Disk("/p/a.dcm".into()),
                file,
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    #[test]
    fn mark_pending_marks_an_added_element_as_absent_on_disk() {
        use crate::commands::{CommandKind, Edit, Source};
        use sigiledit_dicom::ElementPath;
        let mut workspace = one_file(file());
        let id = FileId(0);
        workspace
            .apply(
                CommandKind::SwitchToUtf8,
                vec![Edit::InsertElement {
                    file: id,
                    path: ElementPath::top(0x0008_0080),
                    element: text(0x0008_0080, b"LO", b"CLINIC"),
                }],
                Source::User,
            )
            .unwrap();
        let mut listed = rows(
            &workspace.get(id).unwrap().file,
            &TagExpansion::new(),
            &PrivateDictionaries::new(),
        );
        mark_pending(&mut listed, id, &workspace);
        let added = listed.iter().find(|row| row.tag == "(0008,0080)").unwrap();
        assert_eq!(added.old_value.as_deref(), Some(crate::diff::ABSENT));
        assert_eq!(added.value, "CLINIC");
        assert!(!added.overridden);
    }

    // @req-8.4: a value written anyway is marked, to be shown in red.
    #[test]
    fn mark_pending_marks_an_overridden_value() {
        use crate::commands::{CommandKind, Edit, Source};
        use sigiledit_dicom::ElementPath;
        let mut workspace = one_file(file());
        let id = FileId(0);
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::SetValue {
                    file: id,
                    path: ElementPath::top(0x0008_0005),
                    value: b"not a term".to_vec(),
                    overridden: true,
                }],
                Source::User,
            )
            .unwrap();
        let mut listed = rows(
            &workspace.get(id).unwrap().file,
            &TagExpansion::new(),
            &PrivateDictionaries::new(),
        );
        mark_pending(&mut listed, id, &workspace);
        let charset = row(&listed, "(0008,0005)");
        assert!(charset.overridden && charset.old_value.is_some());
        assert!(!row(&listed, "(0010,0010)").overridden);
    }

    /// The rows of the workspace's one file as the tag table lists them,
    /// deleted elements included.
    fn with_deleted(workspace: &Workspace, expansion: &TagExpansion) -> Vec<TagRow> {
        let id = FileId(0);
        let mut listed = rows(
            &workspace.get(id).unwrap().file,
            expansion,
            &PrivateDictionaries::new(),
        );
        mark_pending(&mut listed, id, workspace);
        mark_deleted(&mut listed, id, workspace);
        listed
    }

    // @req-4.1: a deletion is marked in the tag tree, where the element was.
    #[test]
    fn mark_deleted_lists_deleted_elements_in_tag_order_where_they_were() {
        use crate::commands::{CommandKind, Edit, Source};
        use sigiledit_dicom::{ElementPath, PathStep};
        let mut workspace = one_file(file());
        let id = FileId(0);
        let mut expansion = TagExpansion::new();
        expansion.expand_all(&workspace.get(id).unwrap().file);
        let before = with_deleted(&workspace, &expansion);
        assert!(before.iter().all(|row| !row.deleted));

        let first_beam = PathStep {
            sequence: 0x300A_00B0,
            item: 0,
        };
        workspace
            .apply(
                CommandKind::DeleteElement,
                vec![
                    Edit::delete_element(id, ElementPath::top(0x0008_0005)),
                    Edit::delete_element(id, ElementPath::nested(vec![first_beam], 0x300A_00C0)),
                ],
                Source::User,
            )
            .unwrap();
        // The beam sequence moved up one place: open it again where it is.
        let mut expansion = TagExpansion::new();
        expansion.expand_all(&workspace.get(id).unwrap().file);
        let listed = with_deleted(&workspace, &expansion);
        assert_eq!(
            labels(&listed),
            [
                (0, "(0002,0010)"),
                (0, "(0008,0005)"),
                (0, "(0010,0010)"),
                (0, "(0010,0010)"),
                (0, "(300A,00B0)"),
                (1, "Item 1"),
                (2, "(300A,00C0)"),
                (2, "(300A,0111)"),
                (3, "Item 1"),
                (4, "(300A,011E)"),
                (1, "Item 2"),
                (2, "(300A,00C0)"),
            ]
            .map(|(depth, label)| (depth, label.to_owned()))
        );
        let deleted: Vec<(usize, &str, &str, Option<&str>)> = listed
            .iter()
            .enumerate()
            .filter(|(_, row)| row.deleted)
            .map(|(at, row)| {
                (
                    at,
                    row.tag.as_str(),
                    row.value.as_str(),
                    row.old_value.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            deleted,
            [
                (1, "(0008,0005)", DELETED, Some("ISO_IR 100")),
                (6, "(300A,00C0)", DELETED, Some("1")),
            ]
        );
        // A deleted row's path resolves to nothing in the file.
        let file = &workspace.get(id).unwrap().file;
        for row in listed.iter().filter(|row| row.deleted) {
            assert!(row.path.element(file).is_none());
            assert!(row.path.element_path(file).is_none());
            assert!(!row.has_caret);
        }

        // In a closed item, nothing is listed; at the top level, always.
        let closed = with_deleted(&workspace, &TagExpansion::new());
        let deleted: Vec<&str> = closed
            .iter()
            .filter(|row| row.deleted)
            .map(|row| row.tag.as_str())
            .collect();
        assert_eq!(deleted, ["(0008,0005)"]);

        workspace.undo().unwrap();
        let mut expansion = TagExpansion::new();
        expansion.expand_all(&workspace.get(id).unwrap().file);
        assert_eq!(with_deleted(&workspace, &expansion), before);
    }

    /// The corpus plan with `change` made, in a workspace, its rows with
    /// `expansion`, and the check of it.
    fn checked_plan(
        change: impl FnOnce(&mut DicomFile),
        open: impl FnOnce(&DicomFile, &mut TagExpansion),
    ) -> (Vec<TagRow>, crate::Results) {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let bytes = &corpus
            .files
            .iter()
            .find(|f| f.name == "good/rtplan.dcm")
            .unwrap()
            .bytes;
        let mut file =
            sigiledit_dicom::parse_bytes(bytes, sigiledit_dicom::LoadMode::HeaderFirst).unwrap();
        change(&mut file);
        let mut expansion = TagExpansion::new();
        open(&file, &mut expansion);
        let workspace = one_file(file);
        let open_file = &workspace.get(FileId(0)).unwrap().file;
        let rows = rows(open_file, &expansion, &PrivateDictionaries::new());
        let results = crate::check(&workspace, &crate::CheckOptions::default());
        (rows, results)
    }

    fn beam_sequence(file: &DicomFile) -> NodePath {
        let index = file
            .body
            .elements
            .iter()
            .position(|e| e.tag == 0x300A_00B0)
            .unwrap();
        NodePath::top(Part::Body, index, 0x300A_00B0)
    }

    fn remove_in_first_beam(file: &mut DicomFile, tag: u32) {
        let element = file
            .body
            .elements
            .iter_mut()
            .find(|e| e.tag == 0x300A_00B0)
            .unwrap();
        let Value::Sequence(beams) = &mut element.value else {
            panic!("the beams")
        };
        beams.items[0].data_set.elements.retain(|e| e.tag != tag);
    }

    // @req-13.2 @unit: a row whose element breaks a rule carries its
    // warning; a missing attribute is listed in tag order where it would be.
    #[test]
    fn mark_issues_gives_warnings_and_lists_missing_attributes_in_tag_order() {
        let (mut rows, results) = checked_plan(
            |file| {
                file.body.elements.retain(|e| e.tag != 0x0008_0090);
                let date = file
                    .body
                    .elements
                    .iter_mut()
                    .find(|e| e.tag == 0x0008_0020)
                    .unwrap();
                date.value = Value::Bytes(b"2026-01-01".to_vec());
            },
            |_, _| {},
        );
        let before = rows.len();
        mark_issues(&mut rows, FileId(0), &results);
        assert_eq!(rows.len(), before + 1);
        let date = row(&rows, "(0008,0020)");
        let issue = date.issue.as_ref().unwrap();
        assert_eq!(issue.label, "VR");
        assert!(
            issue
                .tooltip
                .starts_with("\"2026-01-01\" is not a date in the form YYYYMMDD. "),
            "{}",
            issue.tooltip
        );
        assert!(!date.missing);
        assert!(row(&rows, "(0010,0010)").issue.is_none());
        // Referring Physician's Name, between its neighbours.
        let at = rows.iter().position(|r| r.tag == "(0008,0090)").unwrap();
        let missing = &rows[at];
        assert!(missing.missing && !missing.deleted);
        assert_eq!(missing.value, MISSING);
        assert_eq!(missing.value_kind, ValueKind::Empty);
        assert_eq!((missing.vr.as_str(), missing.vm.as_str()), ("PN", "1"));
        assert_eq!(missing.name, "Referring Physician's Name");
        assert_eq!(missing.issue.as_ref().unwrap().label, "Missing");
        assert!(rows[at - 1].tag.as_str() < "(0008,0090)");
        assert!(rows[at + 1].tag.as_str() > "(0008,0090)");
        assert_eq!(missing.path.levels[0].element, MISSING_INDEX);
        assert!(
            missing
                .path
                .element(&crate::tags::path::tests::file())
                .is_none()
        );
    }

    // @req-13.2 @unit: a File Meta Information row whose value breaks its
    // VR carries its warning, as a body row does.
    #[test]
    fn mark_issues_marks_a_file_meta_information_row() {
        let uid = b"1.3.6.1.4.1.25111.0023.20160219.144712.00.1.00.0001";
        let (mut rows, results) = checked_plan(
            |file| {
                let element = file
                    .meta
                    .elements
                    .iter_mut()
                    .find(|e| e.tag == 0x0002_0003)
                    .unwrap();
                element.value = Value::Bytes(uid.to_vec());
            },
            |_, _| {},
        );
        mark_issues(&mut rows, FileId(0), &results);
        let meta = row(&rows, "(0002,0003)");
        assert_eq!(meta.path.part, Part::Meta);
        let issue = meta.issue.as_ref().expect("the meta row's warning");
        assert_eq!(issue.label, "VR");
        assert!(
            issue
                .tooltip
                .contains("components 0023, 00, 00 and 0001 start with 0"),
            "{}",
            issue.tooltip
        );
        assert!(
            issue.tooltip.ends_with(". DICOM PS3.5 2026c · 9.1."),
            "{}",
            issue.tooltip
        );
    }

    // @req-13.2 @unit: an attribute missing in an item is listed only while
    // the item is open.
    #[test]
    fn a_missing_attribute_in_an_item_is_listed_only_while_the_item_is_open() {
        let change = |file: &mut DicomFile| remove_in_first_beam(file, 0x300A_00B2);
        let (mut closed, results) = checked_plan(change, |_, _| {});
        let before = closed.len();
        mark_issues(&mut closed, FileId(0), &results);
        assert_eq!(closed.len(), before, "the beams are closed");

        let (mut open, results) = checked_plan(change, |file, expansion| {
            let beams = beam_sequence(file);
            expansion.toggle(&beams);
            expansion.toggle(&beams.item_at(0).unwrap());
        });
        mark_issues(&mut open, FileId(0), &results);
        let at = open.iter().position(|r| r.missing).expect("a missing row");
        let missing = &open[at];
        assert_eq!(missing.tag, "(300A,00B2)");
        assert_eq!(missing.depth, 2);
        assert_eq!(missing.path.parent(), Some(open[at].path.parent().unwrap()));
        assert!(open[at - 1].depth >= 2 || open[at - 1].kind == TagRowKind::Item);
        let siblings: Vec<&str> = open
            .iter()
            .filter(|r| r.depth == 2 && r.path.parent() == missing.path.parent())
            .map(|r| r.tag.as_str())
            .collect();
        let mut sorted = siblings.clone();
        sorted.sort_unstable();
        assert_eq!(siblings, sorted, "in tag order");
    }

    #[test]
    fn a_deleted_element_at_the_end_of_a_data_set_is_listed_after_the_rows_beneath_the_last() {
        use crate::commands::{CommandKind, Edit, Source};
        use sigiledit_dicom::ElementPath;
        let mut file = file();
        file.body.elements.push(text(0x7FE1_0010, b"LO", b"LAST"));
        let mut workspace = one_file(file);
        let id = FileId(0);
        let mut expansion = TagExpansion::new();
        expansion.expand_all(&workspace.get(id).unwrap().file);
        workspace
            .apply(
                CommandKind::DeleteElement,
                vec![Edit::delete_element(id, ElementPath::top(0x7FE1_0010))],
                Source::User,
            )
            .unwrap();
        let listed = with_deleted(&workspace, &expansion);
        let last = listed.last().unwrap();
        assert!(last.deleted);
        assert_eq!((last.depth, last.tag.as_str()), (0, "(7FE1,0010)"));
    }

    const BEAMS: u32 = 0x300A_00B0;
    const CONTROL_POINTS: u32 = 0x300A_0111;
    const GANTRY_ANGLE: u32 = 0x300A_011E;

    /// The steps to the first control point of the first beam.
    fn first_point_steps() -> Vec<sigiledit_dicom::PathStep> {
        use sigiledit_dicom::PathStep;
        vec![
            PathStep {
                sequence: BEAMS,
                item: 0,
            },
            PathStep {
                sequence: CONTROL_POINTS,
                item: 0,
            },
        ]
    }

    /// The corpus plan, with the structure set it refers to, its first
    /// beam's first Gantry Angle not a DS: one warning, two sequences deep.
    fn plan_with_a_deep_warning() -> Workspace {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let parse = |name: &str| {
            let bytes = &corpus.files.iter().find(|f| f.name == name).unwrap().bytes;
            sigiledit_dicom::parse_bytes(bytes, sigiledit_dicom::LoadMode::HeaderFirst).unwrap()
        };
        let mut plan = parse("good/rtplan.dcm");
        let mut data_set = &mut plan.body;
        for step in first_point_steps() {
            let element = data_set
                .elements
                .iter_mut()
                .find(|e| e.tag == step.sequence)
                .unwrap();
            let Value::Sequence(sequence) = &mut element.value else {
                panic!("a sequence")
            };
            data_set = &mut sequence.items[step.item].data_set;
        }
        let angle = data_set
            .elements
            .iter_mut()
            .find(|e| e.tag == GANTRY_ANGLE)
            .unwrap();
        angle.value = Value::Bytes(b"ab".to_vec());
        angle.length = sigiledit_dicom::Length::Defined(2);
        let mut workspace = one_file(plan);
        workspace.add(crate::open::LoadBatch {
            loaded: vec![crate::open::Loaded {
                location: crate::Location::Disk("/p/b.dcm".into()),
                file: parse("good/rtstruct.dcm"),
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    /// The rows of the plan with `expansion`, marked with its check.
    fn marked(workspace: &Workspace, expansion: &TagExpansion) -> Vec<TagRow> {
        let id = FileId(0);
        let mut listed = rows(
            &workspace.get(id).unwrap().file,
            expansion,
            &PrivateDictionaries::new(),
        );
        let results = crate::check(workspace, &crate::CheckOptions::default());
        mark_issues(&mut listed, id, &results);
        listed
    }

    /// The (depth, label, inside) of each sequence and item row.
    fn insides(rows: &[TagRow]) -> Vec<(usize, String, usize)> {
        rows.iter()
            .filter(|row| row.kind != TagRowKind::Element)
            .map(|row| {
                let label = if row.tag.is_empty() {
                    row.name.clone()
                } else {
                    row.tag.clone()
                };
                (row.depth, label, row.inside)
            })
            .collect()
    }

    fn inside_of(rows: &[TagRow], depth: usize, label: &str) -> Vec<usize> {
        insides(rows)
            .into_iter()
            .filter(|(d, l, _)| *d == depth && l == label)
            .map(|(_, _, inside)| inside)
            .collect()
    }

    // @req-13.2 @unit: a closed sequence counts the warnings below it; open,
    // it counts none, as they are listed beneath it.
    #[test]
    fn a_closed_sequence_counts_the_warnings_inside_and_an_open_one_does_not() {
        let workspace = plan_with_a_deep_warning();
        let file = &workspace.get(FileId(0)).unwrap().file;
        let closed = marked(&workspace, &TagExpansion::new());
        assert_eq!(inside_of(&closed, 0, "(300A,00B0)"), [1]);
        assert!(
            closed
                .iter()
                .filter(|row| row.tag != "(300A,00B0)")
                .all(|row| row.inside == 0),
            "{:?}",
            insides(&closed)
        );

        let mut expansion = TagExpansion::new();
        expansion.toggle(&beam_sequence(file));
        let open = marked(&workspace, &expansion);
        assert_eq!(inside_of(&open, 0, "(300A,00B0)"), [0]);
        // Each closed item counts only its own: the first beam's.
        assert_eq!(inside_of(&open, 1, "Item 1"), [1]);
        assert_eq!(inside_of(&open, 1, "Item 2"), [0]);

        // Closed again, the count is back.
        expansion.toggle(&beam_sequence(file));
        assert_eq!(
            inside_of(&marked(&workspace, &expansion), 0, "(300A,00B0)"),
            [1]
        );
    }

    // @req-13.2 @unit: a warning two sequences deep is counted on every
    // closed sequence and item above it, down to its own item.
    #[test]
    fn a_warning_two_sequences_deep_is_counted_on_each_closed_row_above_it() {
        let workspace = plan_with_a_deep_warning();
        let file = &workspace.get(FileId(0)).unwrap().file;
        let beams = beam_sequence(file);
        let first = beams.item_at(0).unwrap();
        let mut expansion = TagExpansion::new();
        expansion.toggle(&beams);
        expansion.toggle(&first);
        let listed = marked(&workspace, &expansion);
        // The first beam is open: its control points are closed.
        assert_eq!(inside_of(&listed, 1, "Item 1"), [0]);
        assert_eq!(inside_of(&listed, 2, "(300A,0111)"), [1]);
        let points = listed
            .iter()
            .find(|row| row.tag == "(300A,0111)")
            .unwrap()
            .path
            .clone();

        expansion.toggle(&points);
        let listed = marked(&workspace, &expansion);
        assert_eq!(inside_of(&listed, 2, "(300A,0111)"), [0]);
        assert_eq!(inside_of(&listed, 3, "Item 1"), [1]);
        assert_eq!(inside_of(&listed, 3, "Item 2"), [0]);

        expansion.toggle(&points.item_at(0).unwrap());
        let listed = marked(&workspace, &expansion);
        assert!(listed.iter().all(|row| row.inside == 0));
        let angle = row(&listed, "(300A,011E)");
        assert_eq!(angle.issue.as_ref().unwrap().label, "VR");
    }

    // @req-13.2 @unit: an attribute missing from a closed item is counted
    // on it and on the sequences above it.
    #[test]
    fn an_attribute_missing_from_a_closed_item_is_counted_on_it() {
        let change = |file: &mut DicomFile| remove_in_first_beam(file, 0x300A_00B2);
        let (mut closed, results) = checked_plan(change, |_, _| {});
        mark_issues(&mut closed, FileId(0), &results);
        assert_eq!(row(&closed, "(300A,00B0)").inside, 1);

        let (mut open, results) = checked_plan(change, |file, expansion| {
            expansion.toggle(&beam_sequence(file));
        });
        mark_issues(&mut open, FileId(0), &results);
        assert_eq!(inside_of(&open, 1, "Item 1"), [1]);
        assert_eq!(inside_of(&open, 1, "Item 2"), [0]);
    }

    // @req-13.2 @unit: an edit that clears the last warning below a closed
    // sequence clears its count.
    #[test]
    fn an_edit_that_clears_the_last_warning_clears_the_count() {
        use crate::commands::{CommandKind, Edit, Source};
        use sigiledit_dicom::ElementPath;
        let mut workspace = plan_with_a_deep_warning();
        let closed = TagExpansion::new();
        assert_eq!(
            inside_of(&marked(&workspace, &closed), 0, "(300A,00B0)"),
            [1]
        );
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    FileId(0),
                    ElementPath::nested(first_point_steps(), GANTRY_ANGLE),
                    "90",
                )],
                Source::User,
            )
            .unwrap();
        let listed = marked(&workspace, &closed);
        assert!(listed.iter().all(|row| row.inside == 0));
        workspace.undo().unwrap();
        assert_eq!(
            inside_of(&marked(&workspace, &closed), 0, "(300A,00B0)"),
            [1]
        );
    }
}
