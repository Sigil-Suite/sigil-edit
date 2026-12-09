// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The reference graph (requirement 5.4; RT views page, *Reference
//! graph*): View › Reference Graph opens it as a tab beside the tag tree.
//! It draws [`sigiledit_model::ReferenceGraph`]: what points at what among
//! the open files, pending edits included.
//!
//! - **Header:** *Reference graph*, its line, and at the right the number
//!   of broken references ([`header_count_text`]), none at zero.
//! - **Nodes:** one box per image series, per RT or REG object and per
//!   missing target, titled and with one line under the title
//!   ([`node_texts`]). A box is drawn normal, selected, with a broken
//!   reference, or as a missing target.
//! - **Groups:** the objects that share a Frame of Reference sit in one
//!   labelled box; those without one in a *(no Frame of Reference)* box.
//!   Missing targets stand in a column at the right ([`layout`]).
//! - **Arrows:** from the referencing object to the object it points at,
//!   solid, or dashed to a missing target.
//! - **Footer:** the objects that share each Frame of Reference, then the
//!   hint ([`footer_text`]).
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
    FrameGroup, GraphNode, NodeKind, ObjectId, PatientTree, ReferenceGraph, Selection, TargetKind,
    Workspace,
};

use crate::ui::{GraphArrow, GraphGroupBox, GraphNodeBox, GraphNodeState};

/// A box's width.
pub const NODE_WIDTH: f32 = 168.0;
/// A box's height.
pub const NODE_HEIGHT: f32 = 52.0;
/// Between two boxes of one row.
pub const NODE_GAP: f32 = 24.0;
/// Between two rows.
pub const ROW_GAP: f32 = 40.0;
/// Between two groups, and between the last group and the missing targets.
pub const GROUP_GAP: f32 = 32.0;
/// Inside a group's box, around its rows.
pub const GROUP_PADDING: f32 = 16.0;
/// Above the rows of a group: its label.
pub const GROUP_LABEL: f32 = 20.0;
/// Around the whole graph.
pub const MARGIN: f32 = 16.0;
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
                    first_series_in(graph, uid)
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

/// The first image series node in the group of Frame of Reference `uid`.
fn first_series_in(graph: &ReferenceGraph, uid: &str) -> Option<usize> {
    let group = graph
        .groups
        .iter()
        .find(|group| group.uid.as_deref() == Some(uid))?;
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

/// The footer: one sentence per Frame of Reference group, *A, B and C share
/// Frame of Reference 2.25.…*, or *A has Frame of Reference …* for one
/// member, the group without one left out; then [`HINT`]. `titles` gives
/// each node's title.
pub fn footer_text(groups: &[FrameGroup], titles: &[String]) -> String {
    let mut sentences: Vec<String> = groups
        .iter()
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
        .collect();
    sentences.push(HINT.to_owned());
    sentences.join(" ")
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
    /// The graph's width and height.
    pub size: (f32, f32),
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

/// Lays out `graph`: each group a box, left to right, its nodes in rows by
/// [`rank`], each row centred, empty rows left out; the missing targets in
/// a column right of the last group.
pub fn layout(graph: &ReferenceGraph) -> Layout {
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
        let row_width =
            |count: usize| count as f32 * NODE_WIDTH + count.saturating_sub(1) as f32 * NODE_GAP;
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
    // The missing targets, in a column.
    let mut y = top;
    let mut right = x - GROUP_GAP;
    for (index, node) in graph.nodes.iter().enumerate() {
        if node.object.is_some() {
            continue;
        }
        nodes[index].x = x;
        nodes[index].y = y;
        y += NODE_HEIGHT + ROW_GAP;
        bottom = bottom.max(y - ROW_GAP);
        right = x + NODE_WIDTH;
    }
    Layout {
        nodes,
        groups,
        size: ((right + MARGIN).max(0.0), bottom + MARGIN),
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

    /// The group boxes, for the window. The same model for the life of the
    /// state, as are [`Self::nodes`] and [`Self::arrows`].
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

    /// Builds the graph of `workspace` again, naming series from `tree`,
    /// lays it out and draws the node of `selection` selected.
    pub fn refresh(&mut self, workspace: &Workspace, tree: &PatientTree, selection: &Selection) {
        self.graph = ReferenceGraph::build(workspace);
        let graph = &self.graph;
        let texts: Vec<NodeTexts> = (0..graph.nodes.len())
            .map(|index| node_texts(graph, index, tree))
            .collect();
        let titles: Vec<String> = texts.iter().map(|t| t.title.clone()).collect();
        let layout = layout(graph);
        let selected = selected_node(graph, selection);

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
                .edges
                .iter()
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
        self.footer = footer_text(&graph.groups, &titles);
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
    use sigiledit_model::{Edge, MissingTarget, PatientKey, SeriesKey};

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
            broken: false,
        }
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
                FrameGroup {
                    uid: Some("2.25.1111111111111".to_owned()),
                    nodes: vec![0, 1, 3, 4],
                },
                FrameGroup {
                    uid: Some("2.25.2222".to_owned()),
                    nodes: vec![5],
                },
                FrameGroup {
                    uid: None,
                    nodes: vec![2],
                },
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
        let group = |uid: Option<&str>, nodes: Vec<usize>| FrameGroup {
            uid: uid.map(str::to_owned),
            nodes,
        };
        assert_eq!(
            footer_text(
                &[
                    group(Some("2.25.661012345678941"), vec![3, 2, 1, 0]),
                    group(Some("1.2"), vec![0]),
                    group(None, vec![1]),
                ],
                &titles
            ),
            "RTDOSE, RTPLAN, RTSTRUCT and CT-Sim share Frame of Reference 2.25.6610…41. \
             CT-Sim has Frame of Reference 1.2. \
             Click a box to select it in the patient tree."
        );
        assert_eq!(
            footer_text(&[group(Some("1.2"), vec![0, 1])], &titles),
            "CT-Sim and RTSTRUCT share Frame of Reference 1.2. Click a box to select it in the patient tree."
        );
        assert_eq!(footer_text(&[group(None, vec![0])], &titles), HINT);
        assert_eq!(group_label(None), "(no Frame of Reference)");
        assert_eq!(group_label(Some("1.2")), "Frame of Reference 1.2");
    }

    #[test]
    fn boxes_do_not_overlap_and_each_group_holds_its_nodes() {
        let graph = graph();
        let layout = layout(&graph);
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
            for &node in &group.nodes {
                assert!(rect.contains(&layout.nodes[node]), "node {node}");
                // Below the label.
                assert!(layout.nodes[node].y >= rect.y + GROUP_LABEL);
            }
        }
        // Rows by rank: the dose above the structure set and the REG, above
        // the CT.
        let y = |i: usize| layout.nodes[i].y;
        assert!(y(3) < y(1) && y(1) == y(4) && y(4) < y(0));
        // The missing target is right of every group.
        let missing = layout.nodes[6];
        assert!(layout.groups.iter().all(|g| g.x + g.width < missing.x));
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
        let layout = layout(&ReferenceGraph::default());
        assert!(layout.nodes.is_empty() && layout.groups.is_empty());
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
}
