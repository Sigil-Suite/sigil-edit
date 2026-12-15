// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The reference graph (requirement 5.4; RT views page, *Reference
//! graph*): the fifth view tab, after Compliance (View › Reference Graph,
//! Ctrl+5). It draws [`sigiledit_model::ReferenceGraph`]: what points at
//! what among the open files, pending edits included.
//!
//! - **Header:** *Reference graph*, its line, and at the right the number
//!   of broken references ([`header_count_text`]), none at zero.
//! - **Sections:** with two patients or more open, one labelled section
//!   per patient, its name and Patient ID as the patient tree shows them
//!   and its own broken references ([`section_count_text`]), in the tree's
//!   order, stacked top to bottom ([`sections`]). With one patient there is
//!   no section frame, and the graph looks as it did before sections.
//! - **Nodes:** one box per image series, per RT or REG object and per
//!   missing target, titled and with one line under the title
//!   ([`node_texts`]). A box is drawn normal, selected, with a broken
//!   reference, or as a missing target.
//! - **Groups:** the objects of one patient that share a Frame of Reference
//!   sit in one labelled box; those without one in a *(no Frame of
//!   Reference)* box. A group's missing targets stand in a column at its
//!   right, inside it, each beside the row of what references it
//!   ([`layout`]).
//! - **Arrows:** from the referencing object to the object it points at,
//!   solid, or dashed to a missing target. None runs from one patient's
//!   section to another's.
//! - **Footer:** per patient, the objects that share each Frame of
//!   Reference, then the hint ([`footer_text`]).
//! - **Selection:** a click on a box selects its object in the patient
//!   tree ([`selection_for`]); the box of what the tree has selected is
//!   drawn selected ([`selected_node`]).
//!
//! The layout and the arrows' paths are worked out here, in graph
//! coordinates, so the window only draws them. Nothing here changes a
//! file.

use std::rc::Rc;

use slint::{Model, ModelRc, VecModel};

use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{
    FrameGroup, GraphNode, NodeKind, ObjectId, PatientKey, PatientTree, ReferenceGraph, Selection,
    TargetKind, Workspace,
};

use crate::ui::{GraphArrow, GraphGroupBox, GraphNodeBox, GraphNodeState, GraphSectionBox};

/// A box's width.
pub const NODE_WIDTH: f32 = 168.0;
/// A box's height.
pub const NODE_HEIGHT: f32 = 52.0;
/// Between two boxes of one row.
pub const NODE_GAP: f32 = 24.0;
/// Between two rows.
pub const ROW_GAP: f32 = 40.0;
/// Between two groups.
pub const GROUP_GAP: f32 = 32.0;
/// Inside a group's box, around its rows.
pub const GROUP_PADDING: f32 = 16.0;
/// Above the rows of a group: its label.
pub const GROUP_LABEL: f32 = 20.0;
/// Around the whole graph.
pub const MARGIN: f32 = 16.0;
/// A patient's section's header band: its label and count.
pub const SECTION_LABEL: f32 = 28.0;
/// Inside a patient's section, around its groups.
pub const SECTION_PADDING: f32 = 12.0;
/// Between two patients' sections.
pub const SECTION_GAP: f32 = 24.0;
/// An arrowhead's length and width.
pub const ARROWHEAD: f32 = 8.0;
/// A dash of a broken arrow or a missing target's border.
pub const DASH: f32 = 6.0;
/// The gap after each dash.
pub const DASH_GAP: f32 = 4.0;

/// The hint at the end of the footer.
pub const HINT: &str = "Click a box to select it in the patient tree.";

/// The header's count: empty with no broken reference, otherwise *1 broken
/// reference* or *N broken references*.
pub fn header_count_text(count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        count_text(count, "broken reference", "broken references")
    }
}

/// A patient's section's count, at the right of its header band: its own
/// broken references, as [`header_count_text`] words them; empty at none.
pub fn section_count_text(count: usize) -> String {
    header_count_text(count)
}

/// `uid` cut to fit a box: its first nine characters, *…* and its last two
/// when it is longer than thirteen, as *2.25.6610…41*; otherwise whole.
pub fn short_uid(uid: &str) -> String {
    let chars: Vec<char> = uid.chars().collect();
    if chars.len() <= 13 {
        return uid.to_owned();
    }
    let head: String = chars[..9].iter().collect();
    let tail: String = chars[chars.len() - 2..].iter().collect();
    format!("{head}…{tail}")
}

/// A box's title and the line under it, and the line as read out, which
/// carries a missing target's whole UID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeTexts {
    /// The title, in weight 600.
    pub title: String,
    /// The muted line under it.
    pub line: String,
    /// The line as read out.
    pub spoken_line: String,
}

/// The name of an image series node, as the patient tree names its
/// series; its Modality when the tree does not have it.
fn series_name(node: &GraphNode, tree: &PatientTree) -> String {
    let name = match &node.object {
        Some(ObjectId::Series(key)) => tree.find_series(key).map(|s| s.name.clone()),
        _ => None,
    };
    name.unwrap_or_else(|| match &node.kind {
        NodeKind::ImageSeries { modality, .. } if !modality.is_empty() => modality.clone(),
        _ => "Series".to_owned(),
    })
}

/// The texts of node `index` of `graph`:
///
/// - an image series: its name as the patient tree gives it, and its
///   instance count;
/// - an RT object: *RTSTRUCT*, *RTPLAN*, *RTDOSE*, and the model's detail;
/// - a registration: *REG*, and for each Frame of Reference it registers,
///   the first image series in that Frame of Reference's group, or the
///   shortened UID, joined by *↔*;
/// - a missing target: *Missing <modality>* by its Referenced SOP Class,
///   or *Missing instance* or *Missing series*, and its shortened UID.
pub fn node_texts(graph: &ReferenceGraph, index: usize, tree: &PatientTree) -> NodeTexts {
    let node = &graph.nodes[index];
    let plain = |title: &str, line: String| NodeTexts {
        title: title.to_owned(),
        spoken_line: line.clone(),
        line,
    };
    match &node.kind {
        NodeKind::ImageSeries { instances, .. } => NodeTexts {
            title: series_name(node, tree),
            line: count_text(*instances, "instance", "instances"),
            spoken_line: count_text(*instances, "instance", "instances"),
        },
        NodeKind::StructureSet => plain("RTSTRUCT", node.detail.clone()),
        NodeKind::Plan | NodeKind::IonPlan => plain("RTPLAN", node.detail.clone()),
        NodeKind::Dose => plain("RTDOSE", node.detail.clone()),
        NodeKind::Registration => {
            let parts: Vec<String> = node
                .registered
                .iter()
                .map(|uid| {
                    first_series_in(graph, &node.patient, uid)
                        .map(|series| series_name(&graph.nodes[series], tree))
                        .unwrap_or_else(|| short_uid(uid))
                })
                .collect();
            let line = if parts.is_empty() {
                sigiledit_model::references::NO_VALUE.to_owned()
            } else {
                parts.join(" ↔ ")
            };
            plain("REG", line)
        }
        NodeKind::Missing(target) => {
            let modality = target
                .class
                .as_deref()
                .and_then(sigiledit_standard::sop_class)
                .map(|class| class.modality.as_str())
                .filter(|modality| !modality.is_empty());
            let title = match (modality, target.kind) {
                (Some(modality), _) => format!("Missing {modality}"),
                (None, TargetKind::SopInstance) => "Missing instance".to_owned(),
                (None, TargetKind::Series) => "Missing series".to_owned(),
                (None, TargetKind::Study) => "Missing study".to_owned(),
                (None, TargetKind::FrameOfReference) => "Missing frame of reference".to_owned(),
            };
            NodeTexts {
                title,
                line: short_uid(&target.uid),
                spoken_line: target.uid.clone(),
            }
        }
    }
}

/// The first image series node in `patient`'s group of Frame of Reference
/// `uid`.
fn first_series_in(graph: &ReferenceGraph, patient: &PatientKey, uid: &str) -> Option<usize> {
    let group = graph
        .groups
        .iter()
        .find(|group| group.patient == *patient && group.uid.as_deref() == Some(uid))?;
    group
        .nodes
        .iter()
        .copied()
        .find(|&node| matches!(graph.nodes[node].kind, NodeKind::ImageSeries { .. }))
}

/// `names` as a list: *A*, *A and B*, *A, B and C*.
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// One sentence per Frame of Reference group of `groups`, *A, B and C
/// share Frame of Reference 2.25.…*, or *A has Frame of Reference …* for
/// one member, the group without one left out. `titles` gives each node's
/// title.
fn group_sentences<'a>(
    groups: impl IntoIterator<Item = &'a FrameGroup>,
    titles: &[String],
) -> Vec<String> {
    groups
        .into_iter()
        .filter_map(|group| {
            let uid = group.uid.as_deref()?;
            let names: Vec<String> = group.nodes.iter().map(|&n| titles[n].clone()).collect();
            let verb = if names.len() == 1 { "has" } else { "share" };
            Some(format!(
                "{} {verb} Frame of Reference {}.",
                listed(&names),
                short_uid(uid)
            ))
        })
        .collect()
}

/// A patient as its section names it: its label, and its Patient ID in
/// brackets when it has one, as *SYNTHETIC^HNC (SYN-HNC-0001)*.
pub fn patient_name(section: &Section) -> String {
    if section.right.is_empty() {
        section.label.clone()
    } else {
        format!("{} ({})", section.label, section.right)
    }
}

/// The footer.
///
/// - With one patient, or none: one sentence per Frame of Reference group
///   (see [`group_sentences`]), then [`HINT`], on one line.
/// - With two or more: a line per patient, in the sections' order, the
///   patient's name ([`patient_name`]), a colon, its groups' sentences, and
///   its broken references when it has any; then [`HINT`] on a line of its
///   own.
///
/// `groups` are the graph's groups, `counts` each section's broken
/// references, and `titles` each node's title.
pub fn footer_text(
    groups: &[FrameGroup],
    sections: &[Section],
    counts: &[usize],
    titles: &[String],
) -> String {
    if sections.len() < 2 {
        let mut sentences = group_sentences(groups, titles);
        sentences.push(HINT.to_owned());
        return sentences.join(" ");
    }
    let mut lines: Vec<String> = sections
        .iter()
        .enumerate()
        .map(|(index, section)| {
            let mut sentences = group_sentences(section.groups.iter().map(|&g| &groups[g]), titles);
            if sentences.is_empty() {
                sentences.push("No Frame of Reference.".to_owned());
            }
            let count = counts.get(index).copied().unwrap_or(0);
            if count > 0 {
                sentences.push(format!("{}.", section_count_text(count)));
            }
            format!("{}: {}", patient_name(section), sentences.join(" "))
        })
        .collect();
    lines.push(HINT.to_owned());
    lines.join("\n")
}

/// A group's label: *Frame of Reference 2.25.…* or *(no Frame of
/// Reference)*.
pub fn group_label(uid: Option<&str>) -> String {
    match uid {
        Some(uid) => format!("Frame of Reference {}", short_uid(uid)),
        None => "(no Frame of Reference)".to_owned(),
    }
}

/// A rectangle in graph coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// The left edge.
    pub x: f32,
    /// The top edge.
    pub y: f32,
    /// The width.
    pub width: f32,
    /// The height.
    pub height: f32,
}

impl Rect {
    fn centre(&self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    fn right(&self) -> f32 {
        self.x + self.width
    }

    fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Whether `other` lies inside this rectangle.
    pub fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    /// Whether the two rectangles share any area.
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// The point where the ray from the centre in direction `(dx, dy)`
    /// leaves the rectangle.
    pub fn border_towards(&self, dx: f32, dy: f32) -> (f32, f32) {
        let (cx, cy) = self.centre();
        let tx = if dx == 0.0 {
            f32::INFINITY
        } else {
            self.width / 2.0 / dx.abs()
        };
        let ty = if dy == 0.0 {
            f32::INFINITY
        } else {
            self.height / 2.0 / dy.abs()
        };
        let t = tx.min(ty);
        (cx + dx * t, cy + dy * t)
    }
}

/// Where everything is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Each node's box, in node order.
    pub nodes: Vec<Rect>,
    /// Each group's box, in group order.
    pub groups: Vec<Rect>,
    /// Each section's box, in section order. With one section it is where
    /// its groups are, and is not drawn ([`Layout::framed`]).
    pub sections: Vec<Rect>,
    /// Whether the sections are drawn, framed and labelled: with two or
    /// more.
    pub framed: bool,
    /// The graph's width and height.
    pub size: (f32, f32),
}

/// One patient's section of the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The patient.
    pub patient: PatientKey,
    /// Its label as the patient tree shows it: the patient's name, or
    /// *(no Patient ID)*.
    pub label: String,
    /// The text at the right of its tree row: the Patient ID and issuer;
    /// empty for the *(no Patient ID)* group.
    pub right: String,
    /// The indices of its groups, in the graph's group order.
    pub groups: Vec<usize>,
}

/// The sections of `graph`, one per patient with a node: in the order of
/// `tree`'s patients, then any patient the tree does not have, in the
/// graph's order, so that nothing is left out. A patient with no node has
/// no section.
pub fn sections(graph: &ReferenceGraph, tree: &PatientTree) -> Vec<Section> {
    let groups_of = |patient: &PatientKey| -> Vec<usize> {
        (0..graph.groups.len())
            .filter(|&g| graph.groups[g].patient == *patient)
            .collect()
    };
    let mut out: Vec<Section> = tree
        .patients
        .iter()
        .map(|patient| Section {
            patient: patient.key.clone(),
            label: patient.label.clone(),
            right: patient.right.clone(),
            groups: groups_of(&patient.key),
        })
        .filter(|section| !section.groups.is_empty())
        .collect();
    for patient in graph.patients() {
        if out.iter().any(|section| section.patient == *patient) {
            continue;
        }
        let (label, right) = match patient {
            PatientKey::Patient { id, issuer } if issuer.is_empty() => (id.clone(), String::new()),
            PatientKey::Patient { id, issuer } => (id.clone(), issuer.clone()),
            PatientKey::NoPatientId => ("(no Patient ID)".to_owned(), String::new()),
        };
        out.push(Section {
            patient: patient.clone(),
            label,
            right,
            groups: groups_of(patient),
        });
    }
    out
}

/// A node's row in its group, top first: doses, plans, structure sets and
/// registrations, then image series.
pub fn rank(kind: &NodeKind) -> usize {
    match kind {
        NodeKind::Dose => 0,
        NodeKind::Plan | NodeKind::IonPlan => 1,
        NodeKind::StructureSet | NodeKind::Registration => 2,
        NodeKind::ImageSeries { .. } | NodeKind::Missing(_) => 3,
    }
}

/// Lays out `graph` by `sections`:
///
/// - the sections stacked top to bottom, each, when [`Layout::framed`],
///   with a header band of [`SECTION_LABEL`] and [`SECTION_PADDING`] round
///   its groups;
/// - in a section, each group a box, left to right, its objects in rows by
///   [`rank`], each row centred, empty rows left out;
/// - a group's missing targets in a column at its right, inside its box,
///   each level with the first row of what references it, or under the one
///   above it where that row is taken.
///
/// With one section nothing is drawn for it, and the groups and objects
/// are where they were before sections; only the missing targets have
/// moved, from a column right of every group into their own group.
pub fn layout(graph: &ReferenceGraph, sections: &[Section]) -> Layout {
    let mut nodes = vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: NODE_WIDTH,
            height: NODE_HEIGHT,
        };
        graph.nodes.len()
    ];
    let mut groups = vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        graph.groups.len()
    ];
    let framed = sections.len() > 1;
    let (inset_x, inset_top, inset_bottom) = if framed {
        (SECTION_PADDING, SECTION_LABEL, SECTION_PADDING)
    } else {
        (0.0, 0.0, 0.0)
    };
    let mut out_sections = Vec::with_capacity(sections.len());
    let mut right = MARGIN;
    let mut y = MARGIN;
    for section in sections {
        let top = y + inset_top;
        let mut x = MARGIN + inset_x;
        let mut bottom = top;
        for &group in &section.groups {
            let rect = layout_group(graph, &graph.groups[group], x, top, &mut nodes);
            bottom = bottom.max(rect.bottom());
            x = rect.right() + GROUP_GAP;
            groups[group] = rect;
        }
        let inner_right = if section.groups.is_empty() {
            x
        } else {
            x - GROUP_GAP
        };
        let rect = Rect {
            x: MARGIN,
            y,
            width: inner_right + inset_x - MARGIN,
            height: bottom + inset_bottom - y,
        };
        right = right.max(rect.right());
        y = rect.bottom() + SECTION_GAP;
        out_sections.push(rect);
    }
    let bottom = out_sections.last().map_or(MARGIN, Rect::bottom);
    Layout {
        nodes,
        groups,
        sections: out_sections,
        framed,
        size: (right + MARGIN, bottom + MARGIN),
    }
}

/// Lays out `group` with its top left corner at `(x, y)`: places its nodes
/// in `nodes` and gives its box.
fn layout_group(
    graph: &ReferenceGraph,
    group: &FrameGroup,
    x: f32,
    y: f32,
    nodes: &mut [Rect],
) -> Rect {
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); 4];
    for &node in &group.nodes {
        rows[rank(&graph.nodes[node].kind)].push(node);
    }
    rows.retain(|row| !row.is_empty());
    let row_width =
        |count: usize| count as f32 * NODE_WIDTH + count.saturating_sub(1) as f32 * NODE_GAP;
    let inner = rows
        .iter()
        .map(|row| row_width(row.len()))
        .fold(NODE_WIDTH, f32::max);
    let top = y + GROUP_PADDING + GROUP_LABEL;
    let row_top = |row: usize| top + row as f32 * (NODE_HEIGHT + ROW_GAP);
    let mut row_of = vec![usize::MAX; graph.nodes.len()];
    for (index, row) in rows.iter().enumerate() {
        let mut node_x = x + GROUP_PADDING + (inner - row_width(row.len())) / 2.0;
        for &node in row {
            nodes[node].x = node_x;
            nodes[node].y = row_top(index);
            row_of[node] = index;
            node_x += NODE_WIDTH + NODE_GAP;
        }
    }
    let mut content_bottom = row_top(rows.len()) - ROW_GAP;
    let mut width = inner + 2.0 * GROUP_PADDING;

    // The missing targets: by the row of what references them, then in
    // node order, each level with that row or under the one above.
    if !group.missing.is_empty() {
        let source_row = |missing: usize| {
            graph
                .edges
                .iter()
                .filter(|edge| edge.to == missing)
                .map(|edge| row_of[edge.from])
                .min()
                .unwrap_or(usize::MAX)
        };
        let mut missing: Vec<(usize, usize)> = group
            .missing
            .iter()
            .map(|&node| (source_row(node), node))
            .collect();
        missing.sort_unstable();
        let column_x = x + GROUP_PADDING + inner + NODE_GAP;
        let mut next = top;
        for (row, node) in missing {
            let wanted = if row == usize::MAX { top } else { row_top(row) };
            let node_y = wanted.max(next);
            nodes[node].x = column_x;
            nodes[node].y = node_y;
            next = node_y + NODE_HEIGHT + ROW_GAP;
        }
        content_bottom = content_bottom.max(next - ROW_GAP);
        width += NODE_GAP + NODE_WIDTH;
    }
    Rect {
        x,
        y,
        width,
        height: content_bottom + GROUP_PADDING - y,
    }
}

/// A number for a path command: one decimal place.
fn n(value: f32) -> String {
    format!("{value:.1}")
}

/// The commands of the segment from `a` to `b`, solid, or dashed: [`DASH`]
/// drawn, [`DASH_GAP`] left out, from `a`.
pub fn segment_commands(a: (f32, f32), b: (f32, f32), dashed: bool) -> String {
    if !dashed {
        return format!("M {} {} L {} {}", n(a.0), n(a.1), n(b.0), n(b.1));
    }
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).sqrt();
    if length == 0.0 {
        return String::new();
    }
    let (ux, uy) = (dx / length, dy / length);
    let mut commands = Vec::new();
    let mut at = 0.0;
    while at < length {
        let end = (at + DASH).min(length);
        commands.push(format!(
            "M {} {} L {} {}",
            n(a.0 + ux * at),
            n(a.1 + uy * at),
            n(a.0 + ux * end),
            n(a.1 + uy * end)
        ));
        at = end + DASH_GAP;
    }
    commands.join(" ")
}

/// An arrow from box `from` to box `to`: the line from border to border
/// along the line between their centres, ending at the arrowhead's base,
/// and the arrowhead, a closed triangle whose tip is on `to`'s border.
pub fn arrow(from: &Rect, to: &Rect, dashed: bool) -> (String, String) {
    let (fx, fy) = from.centre();
    let (tx, ty) = to.centre();
    let (dx, dy) = (tx - fx, ty - fy);
    let length = (dx * dx + dy * dy).sqrt();
    if length == 0.0 {
        return (String::new(), String::new());
    }
    let (ux, uy) = (dx / length, dy / length);
    let start = from.border_towards(ux, uy);
    let tip = to.border_towards(-ux, -uy);
    let base = (tip.0 - ux * ARROWHEAD, tip.1 - uy * ARROWHEAD);
    let half = ARROWHEAD / 2.0;
    let (px, py) = (-uy * half, ux * half);
    let head = format!(
        "M {} {} L {} {} L {} {} Z",
        n(tip.0),
        n(tip.1),
        n(base.0 + px),
        n(base.1 + py),
        n(base.0 - px),
        n(base.1 - py)
    );
    (segment_commands(start, base, dashed), head)
}

/// A missing target's dashed border, in the box's own coordinates, half a
/// pixel inside it.
pub fn dashed_border(width: f32, height: f32) -> String {
    let (l, t, r, b) = (0.5, 0.5, width - 0.5, height - 0.5);
    [
        ((l, t), (r, t)),
        ((r, t), (r, b)),
        ((r, b), (l, b)),
        ((l, b), (l, t)),
    ]
    .iter()
    .map(|&(a, z)| segment_commands(a, z, true))
    .collect::<Vec<_>>()
    .join(" ")
}

/// What a click on node `index` selects in the patient tree: an image
/// series' series row, an RT or REG object's instance row, or nothing for
/// a missing target.
pub fn selection_for(graph: &ReferenceGraph, index: usize) -> Option<Selection> {
    match graph.nodes.get(index)?.object.as_ref()? {
        ObjectId::Series(key) => Some(Selection::Series(key.clone())),
        ObjectId::File(id) => Some(Selection::Instances(vec![*id])),
    }
}

/// The node drawn selected for the patient tree's `selection`: a series'
/// node, or the node of the first selected instance.
pub fn selected_node(graph: &ReferenceGraph, selection: &Selection) -> Option<usize> {
    match selection {
        Selection::None => None,
        Selection::Series(key) => graph.node_of(&ObjectId::Series(key.clone())),
        Selection::Instances(ids) => graph.node_of_file(*ids.first()?),
    }
}

/// The graph's state: the model graph, what the window draws of it, and
/// what each box selects.
pub struct ReferenceGraphState {
    graph: ReferenceGraph,
    sections: Rc<VecModel<GraphSectionBox>>,
    groups: Rc<VecModel<GraphGroupBox>>,
    nodes: Rc<VecModel<GraphNodeBox>>,
    arrows: Rc<VecModel<GraphArrow>>,
    /// Each node's line, without *· selected*.
    lines: Vec<String>,
    header: String,
    footer: String,
    size: (f32, f32),
}

impl Default for ReferenceGraphState {
    fn default() -> Self {
        ReferenceGraphState {
            graph: ReferenceGraph::default(),
            sections: Rc::new(VecModel::default()),
            groups: Rc::new(VecModel::default()),
            nodes: Rc::new(VecModel::default()),
            arrows: Rc::new(VecModel::default()),
            lines: Vec::new(),
            header: String::new(),
            footer: String::new(),
            size: (0.0, 0.0),
        }
    }
}

/// The state a box is drawn in. Selected comes before broken.
fn node_state(node: &GraphNode, selected: bool) -> GraphNodeState {
    if node.object.is_none() {
        GraphNodeState::Missing
    } else if selected {
        GraphNodeState::Selected
    } else if node.broken {
        GraphNodeState::Broken
    } else {
        GraphNodeState::Normal
    }
}

/// A box's line: with *· selected* when selected.
fn shown_line(line: &str, state: GraphNodeState) -> String {
    if state == GraphNodeState::Selected {
        format!("{line} · selected")
    } else {
        line.to_owned()
    }
}

impl ReferenceGraphState {
    /// An empty graph.
    pub fn new() -> Self {
        Self::default()
    }

    /// The patients' section boxes, for the window: none with one patient.
    /// The same model for the life of the state, as are [`Self::groups`],
    /// [`Self::nodes`] and [`Self::arrows`].
    pub fn sections(&self) -> ModelRc<GraphSectionBox> {
        ModelRc::from(self.sections.clone())
    }

    /// The group boxes, for the window.
    pub fn groups(&self) -> ModelRc<GraphGroupBox> {
        ModelRc::from(self.groups.clone())
    }

    /// The node boxes, for the window.
    pub fn nodes(&self) -> ModelRc<GraphNodeBox> {
        ModelRc::from(self.nodes.clone())
    }

    /// The arrows, for the window.
    pub fn arrows(&self) -> ModelRc<GraphArrow> {
        ModelRc::from(self.arrows.clone())
    }

    /// The model graph drawn now.
    pub fn graph(&self) -> &ReferenceGraph {
        &self.graph
    }

    /// The header's count; empty with nothing broken.
    pub fn header(&self) -> &str {
        &self.header
    }

    /// The footer line.
    pub fn footer(&self) -> &str {
        &self.footer
    }

    /// The graph's width and height.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// Builds the graph of `workspace` again, naming series and patients
    /// from `tree`, lays it out and draws the node of `selection` selected.
    pub fn refresh(&mut self, workspace: &Workspace, tree: &PatientTree, selection: &Selection) {
        self.graph = ReferenceGraph::build(workspace);
        let graph = &self.graph;
        let texts: Vec<NodeTexts> = (0..graph.nodes.len())
            .map(|index| node_texts(graph, index, tree))
            .collect();
        let titles: Vec<String> = texts.iter().map(|t| t.title.clone()).collect();
        let sections = sections(graph, tree);
        let counts: Vec<usize> = sections
            .iter()
            .map(|section| graph.broken_count_of(&section.patient))
            .collect();
        let layout = layout(graph, &sections);
        let selected = selected_node(graph, selection);

        let boxes: Vec<GraphSectionBox> = if layout.framed {
            sections
                .iter()
                .zip(&layout.sections)
                .zip(&counts)
                .map(|((section, rect), &count)| {
                    let count = section_count_text(count);
                    let name = patient_name(section);
                    GraphSectionBox {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        label: section.label.clone().into(),
                        id: section.right.clone().into(),
                        accessible: if count.is_empty() {
                            name
                        } else {
                            format!("{name}, {count}")
                        }
                        .into(),
                        count: count.into(),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        self.sections.set_vec(boxes);

        self.groups.set_vec(
            graph
                .groups
                .iter()
                .zip(&layout.groups)
                .map(|(group, rect)| {
                    let label = group_label(group.uid.as_deref());
                    GraphGroupBox {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        accessible: match &group.uid {
                            Some(uid) => format!("Frame of Reference {uid}"),
                            None => label.clone(),
                        }
                        .into(),
                        label: label.into(),
                    }
                })
                .collect::<Vec<_>>(),
        );
        self.arrows.set_vec(
            graph
                .edges_within_patients()
                .map(|edge| {
                    let (line, head) = arrow(
                        &layout.nodes[edge.from],
                        &layout.nodes[edge.to],
                        edge.broken,
                    );
                    GraphArrow {
                        line: line.into(),
                        head: head.into(),
                        broken: edge.broken,
                    }
                })
                .collect::<Vec<_>>(),
        );
        self.lines = texts.iter().map(|t| t.line.clone()).collect();
        self.nodes.set_vec(
            graph
                .nodes
                .iter()
                .enumerate()
                .map(|(index, node)| {
                    let rect = layout.nodes[index];
                    let text = &texts[index];
                    let state = node_state(node, selected == Some(index));
                    GraphNodeBox {
                        index: index as i32,
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        title: text.title.clone().into(),
                        line: shown_line(&text.line, state).into(),
                        state,
                        accessible: format!("{}, {}", text.title, text.spoken_line).into(),
                    }
                })
                .collect::<Vec<_>>(),
        );
        self.header = header_count_text(graph.broken_count());
        self.footer = footer_text(&graph.groups, &sections, &counts, &titles);
        self.size = layout.size;
    }

    /// Draws the node of `selection` selected and no other; changes only
    /// the boxes whose state changes.
    pub fn select(&mut self, selection: &Selection) {
        let selected = selected_node(&self.graph, selection);
        for index in 0..self.nodes.row_count() {
            let (Some(mut row), Some(node)) =
                (self.nodes.row_data(index), self.graph.nodes.get(index))
            else {
                continue;
            };
            let state = node_state(node, selected == Some(index));
            if row.state != state {
                row.state = state;
                row.line = shown_line(&self.lines[index], state).into();
                self.nodes.set_row_data(index, row);
            }
        }
    }

    /// What a click on node `index` selects in the patient tree.
    pub fn selection_at(&self, index: usize) -> Option<Selection> {
        selection_for(&self.graph, index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::{Edge, MissingTarget, SeriesKey};

    fn key(series: &str) -> SeriesKey {
        SeriesKey {
            patient: PatientKey::NoPatientId,
            study_uid: "1".to_owned(),
            series_uid: series.to_owned(),
        }
    }

    fn node(kind: NodeKind, object: Option<ObjectId>, frame: Option<&str>) -> GraphNode {
        let files = match &object {
            Some(ObjectId::File(id)) => vec![*id],
            _ => Vec::new(),
        };
        GraphNode {
            object,
            kind,
            files,
            detail: "detail".to_owned(),
            registered: Vec::new(),
            frame_of_reference: frame.map(str::to_owned),
            patient: PatientKey::NoPatientId,
            broken: false,
        }
    }

    fn group(uid: Option<&str>, nodes: Vec<usize>, missing: Vec<usize>) -> FrameGroup {
        FrameGroup {
            patient: PatientKey::NoPatientId,
            uid: uid.map(str::to_owned),
            nodes,
            missing,
        }
    }

    /// `graph` laid out with the sections it has and no patient tree: one
    /// for a graph of one patient.
    fn laid_out(graph: &ReferenceGraph) -> Layout {
        layout(graph, &sections(graph, &PatientTree::default()))
    }

    fn series(uid: &str, frame: &str) -> GraphNode {
        let mut node = node(
            NodeKind::ImageSeries {
                modality: "CT".to_owned(),
                instances: 3,
            },
            Some(ObjectId::Series(key(uid))),
            Some(frame),
        );
        node.files = vec![sigiledit_model::FileId(uid.len() as u64)];
        node
    }

    fn missing(uid: &str, class: Option<&str>, kind: TargetKind) -> GraphNode {
        node(
            NodeKind::Missing(MissingTarget {
                kind,
                uid: uid.to_owned(),
                class: class.map(str::to_owned),
            }),
            None,
            None,
        )
    }

    /// A graph of two groups and one missing target: CT, RTSTRUCT, RTDOSE
    /// and REG on frame A; MR on frame B; the RTPLAN with none, its arrow
    /// to the missing structure set.
    fn graph() -> ReferenceGraph {
        let file = |n| Some(ObjectId::File(sigiledit_model::FileId(n)));
        let mut reg = node(NodeKind::Registration, file(20), Some("2.25.1111111111111"));
        reg.registered = vec!["2.25.1111111111111".to_owned(), "2.25.99".to_owned()];
        let mut plan = node(NodeKind::Plan, file(11), None);
        plan.broken = true;
        let nodes = vec![
            series("1.1", "2.25.1111111111111"),
            node(NodeKind::StructureSet, file(10), Some("2.25.1111111111111")),
            plan,
            node(NodeKind::Dose, file(12), Some("2.25.1111111111111")),
            reg,
            series("1.22", "2.25.2222"),
            missing(
                "2.25.99020000000000017",
                Some("1.2.840.10008.5.1.4.1.1.481.3"),
                TargetKind::SopInstance,
            ),
        ];
        ReferenceGraph {
            nodes,
            edges: vec![
                Edge {
                    from: 1,
                    to: 0,
                    broken: false,
                },
                Edge {
                    from: 3,
                    to: 2,
                    broken: false,
                },
                Edge {
                    from: 2,
                    to: 6,
                    broken: true,
                },
            ],
            groups: vec![
                group(Some("2.25.1111111111111"), vec![0, 1, 3, 4], Vec::new()),
                group(Some("2.25.2222"), vec![5], Vec::new()),
                group(None, vec![2], vec![6]),
            ],
            broken: vec![sigiledit_model::BrokenObject {
                object: ObjectId::File(sigiledit_model::FileId(11)),
                missing: vec![MissingTarget {
                    kind: TargetKind::SopInstance,
                    uid: "2.25.99020000000000017".to_owned(),
                    class: None,
                }],
            }],
        }
    }

    #[test]
    fn the_header_counts_broken_references_and_is_empty_at_none() {
        assert_eq!(header_count_text(0), "");
        assert_eq!(header_count_text(1), "1 broken reference");
        assert_eq!(header_count_text(2), "2 broken references");
        assert_eq!(header_count_text(1254), "1,254 broken references");
    }

    #[test]
    fn a_long_uid_is_cut_as_on_the_board() {
        assert_eq!(short_uid("2.25.661012345678941"), "2.25.6610…41");
        assert_eq!(short_uid("1.2.840.10008"), "1.2.840.10008");
        assert_eq!(short_uid("1.2.840.100081"), "1.2.840.1…81");
        assert_eq!(short_uid(""), "");
    }

    #[test]
    fn nodes_are_titled_by_kind() {
        let graph = graph();
        let tree = PatientTree::default();
        let texts = |i| node_texts(&graph, i, &tree);
        // Without the series in the tree, its Modality names it.
        assert_eq!(
            texts(0),
            NodeTexts {
                title: "CT".to_owned(),
                line: "3 instances".to_owned(),
                spoken_line: "3 instances".to_owned()
            }
        );
        assert_eq!(texts(1).title, "RTSTRUCT");
        assert_eq!(texts(1).line, "detail");
        assert_eq!(texts(2).title, "RTPLAN");
        assert_eq!(texts(3).title, "RTDOSE");
        // The REG names the first series of each Frame of Reference it
        // registers, or the UID when no group has it.
        assert_eq!(texts(4).title, "REG");
        assert_eq!(texts(4).line, "CT ↔ 2.25.99");
        // A missing target: its modality from its class, and its UID cut,
        // read out whole.
        assert_eq!(
            texts(6),
            NodeTexts {
                title: "Missing RTSTRUCT".to_owned(),
                line: "2.25.9902…17".to_owned(),
                spoken_line: "2.25.99020000000000017".to_owned()
            }
        );
        let mut graph = graph;
        graph.nodes[6] = missing("1.2", None, TargetKind::Series);
        assert_eq!(node_texts(&graph, 6, &tree).title, "Missing series");
        graph.nodes[6] = missing("1.2", Some("1.2.3"), TargetKind::SopInstance);
        assert_eq!(node_texts(&graph, 6, &tree).title, "Missing instance");
    }

    #[test]
    fn the_footer_names_each_frame_of_references_members() {
        let titles: Vec<String> = ["CT-Sim", "RTSTRUCT", "RTPLAN", "RTDOSE"]
            .map(str::to_owned)
            .to_vec();
        let group = |uid: Option<&str>, nodes: Vec<usize>| group(uid, nodes, Vec::new());
        let footer = |groups: &[FrameGroup]| footer_text(groups, &[], &[], &titles);
        assert_eq!(
            footer(&[
                group(Some("2.25.661012345678941"), vec![3, 2, 1, 0]),
                group(Some("1.2"), vec![0]),
                group(None, vec![1]),
            ]),
            "RTDOSE, RTPLAN, RTSTRUCT and CT-Sim share Frame of Reference 2.25.6610…41. \
             CT-Sim has Frame of Reference 1.2. \
             Click a box to select it in the patient tree."
        );
        assert_eq!(
            footer(&[group(Some("1.2"), vec![0, 1])]),
            "CT-Sim and RTSTRUCT share Frame of Reference 1.2. Click a box to select it in the patient tree."
        );
        assert_eq!(footer(&[group(None, vec![0])]), HINT);
        assert_eq!(group_label(None), "(no Frame of Reference)");
        assert_eq!(group_label(Some("1.2")), "Frame of Reference 1.2");
    }

    #[test]
    fn boxes_do_not_overlap_and_each_group_holds_its_nodes() {
        let graph = graph();
        let layout = laid_out(&graph);
        for (i, a) in layout.nodes.iter().enumerate() {
            for b in &layout.nodes[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} and {b:?}");
            }
        }
        for (i, a) in layout.groups.iter().enumerate() {
            for b in &layout.groups[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} and {b:?}");
            }
        }
        for (group, rect) in graph.groups.iter().zip(&layout.groups) {
            for &node in group.nodes.iter().chain(&group.missing) {
                assert!(rect.contains(&layout.nodes[node]), "node {node}");
                // Below the label.
                assert!(layout.nodes[node].y >= rect.y + GROUP_LABEL);
            }
        }
        // Rows by rank: the dose above the structure set and the REG, above
        // the CT.
        let y = |i: usize| layout.nodes[i].y;
        assert!(y(3) < y(1) && y(1) == y(4) && y(4) < y(0));
        // The missing target is in its source's group, right of the plan
        // that references it, level with it.
        let missing = layout.nodes[6];
        assert!(layout.groups[2].contains(&missing));
        assert!(missing.x > layout.nodes[2].x + NODE_WIDTH);
        assert_eq!(missing.y, layout.nodes[2].y);
        // One patient: no section is drawn.
        assert!(!layout.framed);
        assert_eq!(layout.sections.len(), 1);
        // Everything fits the graph's size.
        let all = Rect {
            x: 0.0,
            y: 0.0,
            width: layout.size.0,
            height: layout.size.1,
        };
        assert!(
            layout
                .nodes
                .iter()
                .chain(&layout.groups)
                .all(|r| all.contains(r))
        );
    }

    #[test]
    fn an_empty_graph_has_no_size_to_speak_of() {
        let layout = laid_out(&ReferenceGraph::default());
        assert!(layout.nodes.is_empty() && layout.groups.is_empty());
        assert!(layout.sections.is_empty());
        assert!(layout.size.0 <= 2.0 * MARGIN && layout.size.1 <= 2.0 * MARGIN);
    }

    /// The points of a path's commands, as pairs.
    fn points(commands: &str) -> Vec<(f32, f32)> {
        let numbers: Vec<f32> = commands
            .split_whitespace()
            .filter_map(|word| word.parse().ok())
            .collect();
        numbers.chunks(2).map(|p| (p[0], p[1])).collect()
    }

    /// Whether `point` is on the border of `rect`, within half a pixel.
    fn on_border(point: (f32, f32), rect: &Rect) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() <= 0.11;
        let within_x = point.0 >= rect.x - 0.11 && point.0 <= rect.right() + 0.11;
        let within_y = point.1 >= rect.y - 0.11 && point.1 <= rect.bottom() + 0.11;
        ((near(point.0, rect.x) || near(point.0, rect.right())) && within_y)
            || ((near(point.1, rect.y) || near(point.1, rect.bottom())) && within_x)
    }

    #[test]
    fn arrows_run_from_border_to_border() {
        let from = Rect {
            x: 0.0,
            y: 0.0,
            width: NODE_WIDTH,
            height: NODE_HEIGHT,
        };
        for to in [
            Rect {
                x: 0.0,
                y: 120.0,
                ..from
            },
            Rect {
                x: 300.0,
                y: 0.0,
                ..from
            },
            Rect {
                x: 250.0,
                y: 200.0,
                ..from
            },
            Rect {
                x: -250.0,
                y: -90.0,
                ..from
            },
        ] {
            let (line, head) = arrow(&from, &to, false);
            let line = points(&line);
            let head = points(&head);
            assert_eq!(line.len(), 2);
            assert!(on_border(line[0], &from), "{line:?} from {from:?}");
            // The tip is on the target's border, and the line ends at the
            // head's base, ARROWHEAD before it.
            assert!(on_border(head[0], &to), "{head:?} to {to:?}");
            let base = ((head[1].0 + head[2].0) / 2.0, (head[1].1 + head[2].1) / 2.0);
            let gap = ((base.0 - line[1].0).powi(2) + (base.1 - line[1].1).powi(2)).sqrt();
            assert!(gap < 0.2, "{gap}");
            let length = ((head[0].0 - base.0).powi(2) + (head[0].1 - base.1).powi(2)).sqrt();
            assert!((length - ARROWHEAD).abs() < 0.2, "{length}");
        }
    }

    #[test]
    fn dashes_alternate_six_drawn_and_four_left_out() {
        let commands = segment_commands((0.0, 0.0), (0.0, 33.0), true);
        let points = points(&commands);
        let dashes: Vec<_> = points.chunks(2).map(|p| (p[0].1, p[1].1)).collect();
        assert_eq!(
            dashes,
            [(0.0, 6.0), (10.0, 16.0), (20.0, 26.0), (30.0, 33.0)]
        );
        assert_eq!(
            segment_commands((1.0, 2.0), (3.0, 4.0), false),
            "M 1.0 2.0 L 3.0 4.0"
        );
        // A broken arrow is dashed; its head is whole.
        let to = Rect {
            x: 0.0,
            y: 200.0,
            width: NODE_WIDTH,
            height: NODE_HEIGHT,
        };
        let from = Rect { y: 0.0, ..to };
        let (line, head) = arrow(&from, &to, true);
        assert!(line.matches('M').count() > 1);
        assert_eq!(head.matches('M').count(), 1);
        // The missing target's border is dashed all round.
        let border = dashed_border(NODE_WIDTH, NODE_HEIGHT);
        assert!(border.matches('M').count() > 20);
    }

    #[test]
    fn a_click_selects_a_series_row_an_instance_row_or_nothing() {
        let graph = graph();
        assert_eq!(
            selection_for(&graph, 0),
            Some(Selection::Series(key("1.1")))
        );
        assert_eq!(
            selection_for(&graph, 1),
            Some(Selection::Instances(vec![sigiledit_model::FileId(10)]))
        );
        assert_eq!(selection_for(&graph, 6), None);
        assert_eq!(selection_for(&graph, 99), None);

        assert_eq!(
            selected_node(&graph, &Selection::Series(key("1.1"))),
            Some(0)
        );
        assert_eq!(selected_node(&graph, &Selection::Series(key("9"))), None);
        // An instance selects its object's node: an RT object's, or the
        // node of the series the file is in.
        assert_eq!(
            selected_node(
                &graph,
                &Selection::Instances(vec![
                    sigiledit_model::FileId(12),
                    sigiledit_model::FileId(10)
                ])
            ),
            Some(3)
        );
        assert_eq!(
            selected_node(
                &graph,
                &Selection::Instances(vec![sigiledit_model::FileId(3)])
            ),
            Some(0)
        );
        assert_eq!(selected_node(&graph, &Selection::None), None);
    }

    #[test]
    fn selected_comes_before_broken_and_a_missing_target_stays_missing() {
        let graph = graph();
        assert_eq!(node_state(&graph.nodes[2], false), GraphNodeState::Broken);
        assert_eq!(node_state(&graph.nodes[2], true), GraphNodeState::Selected);
        assert_eq!(node_state(&graph.nodes[0], false), GraphNodeState::Normal);
        assert_eq!(node_state(&graph.nodes[6], true), GraphNodeState::Missing);
        assert_eq!(
            shown_line("PLAN", GraphNodeState::Selected),
            "PLAN · selected"
        );
        assert_eq!(shown_line("PLAN", GraphNodeState::Broken), "PLAN");
    }

    /// The layout before sections (bug 1058): every group left to right,
    /// and every missing target in one column right of the last group.
    fn layout_before_sections(graph: &ReferenceGraph) -> Layout {
        let mut nodes = vec![
            Rect {
                x: 0.0,
                y: 0.0,
                width: NODE_WIDTH,
                height: NODE_HEIGHT,
            };
            graph.nodes.len()
        ];
        let mut groups = Vec::new();
        let mut x = MARGIN;
        let mut bottom = MARGIN;
        let top = MARGIN + GROUP_PADDING + GROUP_LABEL;
        for group in &graph.groups {
            let mut rows: Vec<Vec<usize>> = vec![Vec::new(); 4];
            for &node in &group.nodes {
                rows[rank(&graph.nodes[node].kind)].push(node);
            }
            rows.retain(|row| !row.is_empty());
            let row_width = |count: usize| {
                count as f32 * NODE_WIDTH + count.saturating_sub(1) as f32 * NODE_GAP
            };
            let inner = rows
                .iter()
                .map(|row| row_width(row.len()))
                .fold(NODE_WIDTH, f32::max);
            let width = inner + 2.0 * GROUP_PADDING;
            let mut y = top;
            for row in &rows {
                let mut node_x = x + GROUP_PADDING + (inner - row_width(row.len())) / 2.0;
                for &node in row {
                    nodes[node].x = node_x;
                    nodes[node].y = y;
                    node_x += NODE_WIDTH + NODE_GAP;
                }
                y += NODE_HEIGHT + ROW_GAP;
            }
            let height = (y - ROW_GAP - MARGIN) + GROUP_PADDING;
            groups.push(Rect {
                x,
                y: MARGIN,
                width,
                height,
            });
            bottom = bottom.max(MARGIN + height);
            x += width + GROUP_GAP;
        }
        Layout {
            nodes,
            groups,
            sections: Vec::new(),
            framed: false,
            size: (x - GROUP_GAP + MARGIN, bottom + MARGIN),
        }
    }

    // Bug 1058: with one patient the graph is laid out as before sections,
    // with no section drawn; only the missing targets move, into the group
    // of what references it, which widens by their column.
    #[test]
    fn one_patient_is_laid_out_as_before_but_for_the_missing_targets() {
        let graph = graph();
        let before = layout_before_sections(&graph);
        let now = laid_out(&graph);
        assert!(!now.framed);
        for node in 0..6 {
            assert_eq!(now.nodes[node], before.nodes[node], "node {node}");
        }
        assert_eq!(now.groups[..2], before.groups[..2]);
        assert_eq!(
            now.groups[2],
            Rect {
                width: before.groups[2].width + NODE_GAP + NODE_WIDTH,
                ..before.groups[2]
            }
        );
        // Without a missing target, nothing moves at all.
        let mut whole = graph;
        whole.nodes.truncate(6);
        whole.edges.retain(|edge| edge.to < 6);
        whole.groups[2].missing.clear();
        let before = layout_before_sections(&whole);
        let now = laid_out(&whole);
        assert_eq!(
            (now.nodes, now.groups, now.size),
            (before.nodes, before.groups, before.size)
        );
    }

    // Bug 1058: several missing targets of one group stack in its column,
    // each beside the row of what references it when that place is free.
    #[test]
    fn a_groups_missing_targets_stack_beside_their_sources() {
        let mut graph = graph();
        // The CT (row 3) and the dose (row 0) each miss one more target.
        graph
            .nodes
            .push(missing("2.25.7", None, TargetKind::SopInstance));
        graph
            .nodes
            .push(missing("2.25.8", None, TargetKind::SopInstance));
        graph
            .nodes
            .push(missing("2.25.9", None, TargetKind::SopInstance));
        graph.groups[0].missing = vec![7, 8, 9];
        for (from, to) in [(0, 7), (3, 8), (3, 9)] {
            graph.edges.push(Edge {
                from,
                to,
                broken: true,
            });
        }
        let layout = laid_out(&graph);
        let group = layout.groups[0];
        let column = layout.nodes[8].x;
        for node in [7, 8, 9] {
            let rect = layout.nodes[node];
            assert!(group.contains(&rect), "node {node}");
            assert_eq!(rect.x, column);
            for other in graph.groups[0].nodes.iter() {
                assert!(rect.x > layout.nodes[*other].x + NODE_WIDTH);
            }
        }
        // The dose's beside the dose; the CT's beside the CT, and under it.
        assert_eq!(layout.nodes[8].y, layout.nodes[3].y);
        assert_eq!(layout.nodes[9].y, layout.nodes[3].y + NODE_HEIGHT + ROW_GAP);
        assert_eq!(layout.nodes[7].y, layout.nodes[0].y);
        for (i, a) in layout.nodes.iter().enumerate() {
            for b in &layout.nodes[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} and {b:?}");
            }
        }
        // The group below the last missing target and before the next group.
        assert!(layout.groups[1].x > group.x + group.width);
    }

    fn patient_key(id: &str) -> PatientKey {
        PatientKey::from_parts(id.to_owned(), String::new())
    }

    fn of(patient: &PatientKey, mut node: GraphNode) -> GraphNode {
        node.patient = patient.clone();
        node
    }

    /// Two patients whose files share Frame of Reference 9.9: A's CT and
    /// structure set, and its plan with none, which misses a structure set;
    /// B's CT and REG, which misses the same UID and also points at A's
    /// structure set.
    fn two_patients() -> ReferenceGraph {
        let (a, b) = (patient_key("A"), patient_key("B"));
        let file = |n| Some(ObjectId::File(sigiledit_model::FileId(n)));
        let mut plan = node(NodeKind::Plan, file(11), None);
        plan.broken = true;
        let mut reg = node(NodeKind::Registration, file(20), Some("9.9"));
        reg.broken = true;
        let mut missing_of_b = missing("2.25.5", Some(RTSTRUCT_CLASS), TargetKind::SopInstance);
        missing_of_b.frame_of_reference = Some("9.9".to_owned());
        let nodes = vec![
            of(&a, series("1.1", "9.9")),
            of(&a, node(NodeKind::StructureSet, file(10), Some("9.9"))),
            of(&a, plan),
            of(&b, series("1.22", "9.9")),
            of(&b, reg),
            of(
                &a,
                missing("2.25.5", Some(RTSTRUCT_CLASS), TargetKind::SopInstance),
            ),
            of(&b, missing_of_b),
        ];
        let edge = |from, to, broken| Edge { from, to, broken };
        let target = MissingTarget {
            kind: TargetKind::SopInstance,
            uid: "2.25.5".to_owned(),
            class: None,
        };
        ReferenceGraph {
            nodes,
            edges: vec![
                edge(1, 0, false),
                edge(2, 5, true),
                edge(4, 6, true),
                edge(4, 1, false),
            ],
            groups: vec![
                FrameGroup {
                    patient: a.clone(),
                    ..group(Some("9.9"), vec![0, 1], Vec::new())
                },
                FrameGroup {
                    patient: a.clone(),
                    ..group(None, vec![2], vec![5])
                },
                FrameGroup {
                    patient: b.clone(),
                    ..group(Some("9.9"), vec![3, 4], vec![6])
                },
            ],
            broken: vec![
                sigiledit_model::BrokenObject {
                    object: ObjectId::File(sigiledit_model::FileId(11)),
                    missing: vec![target.clone()],
                },
                sigiledit_model::BrokenObject {
                    object: ObjectId::File(sigiledit_model::FileId(20)),
                    missing: vec![target],
                },
            ],
        }
    }

    const RTSTRUCT_CLASS: &str = "1.2.840.10008.5.1.4.1.1.481.3";

    /// A patient tree of `patients`, each `(id, name)`, with nothing in it.
    fn tree_of(patients: &[(&str, &str)]) -> PatientTree {
        PatientTree {
            patients: patients
                .iter()
                .map(|&(id, name)| sigiledit_model::tree::PatientNode {
                    key: patient_key(id),
                    label: name.to_owned(),
                    right: id.to_owned(),
                    studies: Vec::new(),
                })
                .collect(),
        }
    }

    // Bug 1058: one section per patient with a node, in the patient tree's
    // order; a patient the tree does not have comes last, named by its ID,
    // and a patient with no node has none.
    #[test]
    fn sections_follow_the_patient_tree() {
        let graph = two_patients();
        let tree = tree_of(&[("C", "NOBODY^C"), ("B", "SECOND^B"), ("A", "FIRST^A")]);
        let sections = sections(&graph, &tree);
        let shown: Vec<_> = sections
            .iter()
            .map(|s| (s.label.as_str(), s.right.as_str(), s.groups.clone()))
            .collect();
        assert_eq!(
            shown,
            [("SECOND^B", "B", vec![2]), ("FIRST^A", "A", vec![0, 1])]
        );
        let sections = super::sections(&graph, &tree_of(&[("B", "SECOND^B")]));
        let shown: Vec<_> = sections
            .iter()
            .map(|s| (s.label.as_str(), s.right.as_str(), s.groups.clone()))
            .collect();
        assert_eq!(shown, [("SECOND^B", "B", vec![2]), ("A", "", vec![0, 1])]);
        assert_eq!(patient_name(&sections[0]), "SECOND^B (B)");
        assert_eq!(patient_name(&sections[1]), "A");
    }

    // Bug 1058: two patients never share a section: each node lies inside
    // its own patient's section only, a missing target inside the group of
    // what references it, the sections do not overlap, and no drawn arrow
    // runs from one section to another.
    #[test]
    fn two_patients_are_laid_out_in_sections_of_their_own() {
        let graph = two_patients();
        let sections = sections(&graph, &tree_of(&[("A", "FIRST^A"), ("B", "SECOND^B")]));
        let layout = layout(&graph, &sections);
        assert!(layout.framed);
        assert_eq!(layout.sections.len(), 2);
        let (first, second) = (layout.sections[0], layout.sections[1]);
        assert!(!first.overlaps(&second));
        assert!(first.bottom() + SECTION_GAP <= second.y, "stacked");
        let section_of = |node: usize| {
            sections
                .iter()
                .position(|s| s.patient == graph.nodes[node].patient)
                .unwrap()
        };
        for (node, rect) in layout.nodes.iter().enumerate() {
            let own = section_of(node);
            for (index, section) in layout.sections.iter().enumerate() {
                assert_eq!(
                    section.contains(rect),
                    index == own,
                    "node {node} in section {index}"
                );
            }
        }
        for (index, section) in sections.iter().enumerate() {
            for &group in &section.groups {
                let rect = layout.groups[group];
                assert!(layout.sections[index].contains(&rect), "group {group}");
                // Under the section's header band.
                assert!(rect.y >= layout.sections[index].y + SECTION_LABEL);
                for &missing in &graph.groups[group].missing {
                    assert!(rect.contains(&layout.nodes[missing]), "node {missing}");
                }
            }
        }
        // The drawn arrows stay in their section; the REG's arrow to A's
        // structure set is not drawn.
        let drawn: Vec<_> = graph.edges_within_patients().copied().collect();
        assert_eq!(drawn.len(), 3);
        assert!(!drawn.iter().any(|e| (e.from, e.to) == (4, 1)));
        for edge in &drawn {
            assert_eq!(section_of(edge.from), section_of(edge.to), "{edge:?}");
        }
        let all = Rect {
            x: 0.0,
            y: 0.0,
            width: layout.size.0,
            height: layout.size.1,
        };
        assert!(layout.sections.iter().all(|r| all.contains(r)));
    }

    // Bug 1058: with two patients the footer has a line per patient, named
    // as its section is, with its own broken references; the header band's
    // count is the patient's own.
    #[test]
    fn the_footer_and_counts_are_per_patient() {
        let graph = two_patients();
        let tree = tree_of(&[("A", "FIRST^A"), ("B", "SECOND^B")]);
        let sections = sections(&graph, &tree);
        let counts: Vec<usize> = sections
            .iter()
            .map(|s| graph.broken_count_of(&s.patient))
            .collect();
        assert_eq!(counts, [1, 1]);
        let titles: Vec<String> = (0..graph.nodes.len())
            .map(|i| node_texts(&graph, i, &tree).title)
            .collect();
        assert_eq!(
            footer_text(&graph.groups, &sections, &counts, &titles),
            "FIRST^A (A): CT and RTSTRUCT share Frame of Reference 9.9. 1 broken reference.\n\
             SECOND^B (B): CT and REG share Frame of Reference 9.9. 1 broken reference.\n\
             Click a box to select it in the patient tree."
        );
        // A patient without a Frame of Reference, and with nothing broken.
        let only_plan = Section {
            groups: vec![1],
            ..sections[0].clone()
        };
        assert_eq!(
            footer_text(
                &graph.groups,
                &[only_plan, sections[1].clone()],
                &[0, 0],
                &titles
            ),
            "FIRST^A (A): No Frame of Reference.\n\
             SECOND^B (B): CT and REG share Frame of Reference 9.9.\n\
             Click a box to select it in the patient tree."
        );
        // One patient reads as before sections.
        assert_eq!(
            footer_text(&graph.groups[..1], &sections[..1], &counts[..1], &titles),
            "CT and RTSTRUCT share Frame of Reference 9.9. Click a box to select it in the patient tree."
        );
        assert_eq!(section_count_text(0), "");
        assert_eq!(section_count_text(1), "1 broken reference");
        assert_eq!(section_count_text(3), "3 broken references");
    }
}
