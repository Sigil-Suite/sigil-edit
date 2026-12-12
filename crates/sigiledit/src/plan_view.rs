// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The plan view (requirements 5.2 and 5.10): an RT Plan in the inspector,
//! read-only, from [`sigiledit_model::rt::plan`].
//!
//! - **Photon and electron plans** ([`PlanScope::Beams`]): one row per beam,
//!   *number · name* over *type · radiation type · Beam Meterset · N control
//!   points*. A beam's caret opens its control points. Each control point
//!   shows its gantry, collimator and couch angles, its cumulative MU, its
//!   X1/X2 and Y1/Y2 jaws, and its MLC summarised as *N pairs · M open*; its
//!   caret opens the leaf positions, one row per pair.
//! - **Values in force.** A value a control point inherits shows the value
//!   in force, muted, and its accessible text says *(inherited)*. A value no
//!   control point holds shows *—*.
//! - **Ion and brachytherapy plans**: a read-only summary of fields, and no
//!   edit control (5.10).
//! - **Footer** of a photon or electron plan ([`edit_footer`]): *Scale
//!   MU…* (5.5, [`crate::scale_mu`]), or, for a plan with no Fraction Group
//!   or no Beam Meterset, the message saying so in its place; beside it,
//!   *Shift isocenter…* (5.5, 5.8, [`crate::shift_isocenter`]), or, for a
//!   plan with no Isocenter Position to shift, the message saying so; above
//!   them, while an angle edit is refused, why.
//! - **Angle edits** (5.5, 5.9) of a photon or electron plan: a control
//!   point's gantry, collimator or couch angle that it holds itself can be
//!   clicked ([`AngleAction`]). It is edited in place, and the value typed
//!   is set on every control point of the beam that holds its own value for
//!   that angle ([`sigiledit_model::Workspace::set_angle`]); a bad entry is
//!   marked, with why, and makes no command. The gantry angle of an arc
//!   beam opens the arc dialog instead ([`crate::arc_edit`]). A value the
//!   control point inherits, or that no control point holds, cannot be
//!   clicked. Nothing else in the rows is editable: MLC positions, jaws and
//!   MU are read-only.
//! - **Selection** is two-way with the tag tree: a beam row stands for its
//!   Beam Sequence item, a control point row for its Control Point Sequence
//!   item ([`crate::inspector_view::row_for`]). When the tag tree selects
//!   inside a control point of a closed beam, the beam opens.
//!
//! Only the rows of what is open are built, so an arc of 180 control
//! points costs nothing until it is opened, and then only its rows on screen
//! are drawn. The rows are read from the file as the workspace holds it, so
//! a pending edit shows at once; while the same file is shown, what is open
//! stays open.
//!
//! # Number formats
//!
//! Angles to one decimal with *°*; jaw and leaf positions in mm to one
//! decimal; MU to two decimals. A negative number has a minus sign (−), and
//! a value that rounds to zero has none.

use std::collections::HashSet;
use std::rc::Rc;

use slint::{Model, ModelRc, VecModel};

use sigiledit_model::rt::mu::parse_entry;
use sigiledit_model::tree::labels::count_text;
use sigiledit_model::{
    Angle, AngleError, Beam, BeamPlan, ControlPoint, FileId, Held, MuError, NodePath, OpenFile,
    PlanScope, PlanSummary, beams, mu_groups, plan_isocenters, scope, summary,
};

use crate::inspector_view::row_for;
use crate::ui::{AngleAction, PlanField, PlanRow, PlanRowKind};

/// What shows for a value no control point holds, or that cannot be worked
/// out.
pub const ABSENT: &str = "—";

/// The height of a beam row, in px: the window draws it so.
pub const BEAM_ROW_HEIGHT: f32 = 44.0;
/// The height of a control point row, in px.
pub const POINT_ROW_HEIGHT: f32 = 64.0;
/// The height of a leaf pair row, in px.
pub const LEAF_ROW_HEIGHT: f32 = 22.0;

/// What the view shows of a plan.
#[derive(Clone, Debug, PartialEq)]
pub enum PlanContent {
    /// A photon or electron plan's beams.
    Beams(BeamPlan),
    /// An ion or brachytherapy plan's summary.
    Summary(PlanSummary),
}

/// What the view shows of `open`, as the workspace holds it, pending edits
/// included: its beams or its summary, by its scope; `None` when it is not a
/// plan.
pub fn content_of(open: &OpenFile) -> Option<PlanContent> {
    let file = &open.file;
    match scope(file)? {
        PlanScope::Beams => Some(PlanContent::Beams(beams(file))),
        other => Some(PlanContent::Summary(summary(file, other))),
    }
}

/// The plan view's footer for a plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditFooter {
    /// Whether it shows: a photon or electron plan (5.10).
    pub shown: bool,
    /// Why *Scale MU…* is not offered in it; empty when it is.
    pub mu_message: String,
    /// Why *Shift isocenter…* is not offered in it; empty when it is.
    pub isocenter_message: String,
}

/// The plan view's footer for `open`: see [`EditFooter`].
pub fn edit_footer(open: Option<&OpenFile>) -> EditFooter {
    let Some(open) = open else {
        return EditFooter::default();
    };
    let mu_message = match mu_groups(&open.file) {
        Ok(_) => String::new(),
        Err(MuError::NotPhotonOrElectron) => return EditFooter::default(),
        Err(error) => error.to_string(),
    };
    let isocenter_message = match plan_isocenters(&open.file) {
        Ok(_) => String::new(),
        Err(error) => error.to_string(),
    };
    EditFooter {
        shown: true,
        mu_message,
        isocenter_message,
    }
}

/// What clicking one angle of a control point does: nothing, for a value
/// it inherits or that is absent; an edit in place; or, for the gantry
/// angle of an arc beam, the arc dialog (5.9).
pub fn angle_action(beam: &Beam, point: &ControlPoint, angle: Angle) -> AngleAction {
    match angle.held(point) {
        Held::Own(_) if angle == Angle::Gantry && beam.is_arc() => AngleAction::Arc,
        Held::Own(_) => AngleAction::Edit,
        _ => AngleAction::None,
    }
}

/// An angle typed in place: a number, with or without a trailing *°*.
/// Anything else, an empty entry included, is refused.
pub fn parse_angle(text: &str) -> Result<f64, AngleError> {
    let text = text.trim();
    let text = text.strip_suffix('°').unwrap_or(text);
    parse_entry(text).ok_or(AngleError::BadAngle)
}

/// The text an in-place edit starts with: the value as the file holds it,
/// in its shortest form, with no *°*.
pub fn edit_start_text(value: f64) -> String {
    format!("{value}")
}

/// The field of a control point row an angle is: 0 gantry, 1 collimator, 2
/// couch, as the window numbers them.
pub fn angle_field(angle: Angle) -> i32 {
    match angle {
        Angle::Gantry => 0,
        Angle::Collimator => 1,
        Angle::Couch => 2,
    }
}

/// The angle of field `field` of a control point row; `None` for any other
/// number.
pub fn field_angle(field: i32) -> Option<Angle> {
    match field {
        0 => Some(Angle::Gantry),
        1 => Some(Angle::Collimator),
        2 => Some(Angle::Couch),
        _ => None,
    }
}

/// `value` to `decimals` decimals, with a minus sign (−) when negative and
/// none when it rounds to zero.
pub fn fixed(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        Some(rest) => format!("−{rest}"),
        None => text,
    }
}

/// An angle: *181.0°*.
pub fn angle_text(value: f64) -> String {
    format!("{}°", fixed(value, 1))
}

/// A jaw or leaf position, in mm: *−50.0*.
pub fn mm_text(value: f64) -> String {
    fixed(value, 1)
}

/// An MU value: *13.97*; *—* when unknown.
pub fn mu_text(value: Option<f64>) -> String {
    value.map_or_else(|| ABSENT.to_owned(), |mu| fixed(mu, 2))
}

/// A held value as `format` writes it, or *—* when absent, and whether it
/// is inherited.
pub fn held_text<T>(held: &Held<T>, format: impl Fn(&T) -> String) -> (String, bool) {
    match held.value() {
        Some(value) => (format(value), held.is_inherited()),
        None => (ABSENT.to_owned(), false),
    }
}

/// A pair of jaws, *−50.0 / 50.0*, each *—* when absent, and whether the
/// pair is inherited: some of it is, and none of it is the control point's
/// own.
pub fn jaw_pair_text(first: &Held<f64>, second: &Held<f64>) -> (String, bool) {
    let (a, _) = held_text(first, |v| mm_text(*v));
    let (b, _) = held_text(second, |v| mm_text(*v));
    let own = matches!(first, Held::Own(_)) || matches!(second, Held::Own(_));
    let inherited = !own && (first.is_inherited() || second.is_inherited());
    (format!("{a} / {b}"), inherited)
}

/// The leaf pairs of an MLC: bank A is the first half of its positions,
/// bank B the second.
pub fn leaf_pairs(positions: &[f64]) -> Vec<(f64, f64)> {
    let pairs = positions.len() / 2;
    (0..pairs)
        .map(|pair| (positions[pair], positions[pairs + pair]))
        .collect()
}

/// The MLC summary: *20 pairs · 16 open*, a pair open when its B leaf is
/// beyond its A leaf; *—* with no MLC.
pub fn mlc_text(mlc: Option<&Vec<f64>>) -> String {
    let Some(positions) = mlc else {
        return ABSENT.to_owned();
    };
    let pairs = leaf_pairs(positions);
    let open = pairs.iter().filter(|(a, b)| b - a > 0.0).count();
    format!("{} · {open} open", count_text(pairs.len(), "pair", "pairs"))
}

/// A leaf pair's row: *Pair 7 · A −12.5 · B 14.0*, pairs counted from 1.
pub fn leaf_text(pair: usize, a: f64, b: f64) -> String {
    format!("Pair {} · A {} · B {}", pair + 1, mm_text(a), mm_text(b))
}

/// `text`, or *—* when `None`.
fn or_absent(text: Option<&str>) -> &str {
    text.unwrap_or(ABSENT)
}

/// A beam row's first line: *1 · ARC1*.
pub fn beam_title(beam: &Beam) -> String {
    format!(
        "{} · {}",
        or_absent(beam.number.as_deref()),
        or_absent(beam.name.as_deref())
    )
}

/// A beam row's second line: *DYNAMIC · PHOTON · 250.00 MU · 180 control
/// points*, with *—* for what is absent.
pub fn beam_detail(beam: &Beam) -> String {
    let meterset = beam
        .meterset
        .map_or_else(|| ABSENT.to_owned(), |mu| format!("{} MU", fixed(mu, 2)));
    format!(
        "{} · {} · {meterset} · {}",
        or_absent(beam.beam_type.as_deref()),
        or_absent(beam.radiation_type.as_deref()),
        count_text(beam.control_points.len(), "control point", "control points")
    )
}

/// A control point's title: *CP 12*, from its Control Point Index.
pub fn point_title(point: &ControlPoint) -> String {
    format!("CP {}", or_absent(point.index.as_deref()))
}

/// What one field reads out: *gantry 181.0°*, then * (inherited)* when it
/// is.
fn spoken(name: &str, (text, inherited): &(String, bool)) -> String {
    if *inherited {
        format!("{name} {text} (inherited)")
    } else {
        format!("{name} {text}")
    }
}

/// The line under the title: *RTPLAN · <label> · N beams*, or the plan
/// type of a summary; *RTPLAN · N beams* without a label.
pub fn subtitle_text(content: &PlanContent) -> String {
    match content {
        PlanContent::Beams(plan) => {
            let beams = count_text(plan.beams.len(), "beam", "beams");
            match &plan.label {
                Some(label) => format!("RTPLAN · {label} · {beams}"),
                None => format!("RTPLAN · {beams}"),
            }
        }
        PlanContent::Summary(summary) => format!("RTPLAN · {}", summary.plan_type()),
    }
}

/// The fields of a summary, each a label and its value: *Plan label*, *Plan
/// type*, then *Ion beams* for an ion plan, or *Application setups* and
/// *Sources* for a brachytherapy plan.
pub fn summary_fields(summary: &PlanSummary) -> Vec<(&'static str, String)> {
    let mut fields = vec![
        ("Plan label", or_absent(summary.label.as_deref()).to_owned()),
        ("Plan type", summary.plan_type().to_owned()),
    ];
    match summary.scope {
        PlanScope::Ion => fields.push(("Ion beams", summary.ion_beams.to_string())),
        _ => {
            fields.push(("Application setups", summary.application_setups.to_string()));
            fields.push(("Sources", summary.sources.to_string()));
        }
    }
    fields
}

/// What a row of the view stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    /// A beam, by its place in the plan.
    Beam(usize),
    /// A beam's control point.
    Point(usize, usize),
    /// A leaf pair of a control point's MLC.
    Leaf(usize, usize, usize),
}

/// The window's row for a beam.
fn beam_row(index: usize, beam: &Beam, open: bool, selected: bool) -> PlanRow {
    let title = beam_title(beam);
    let detail = beam_detail(beam);
    PlanRow {
        index: index as i32,
        kind: PlanRowKind::Beam,
        accessible: format!("Beam {title}, {detail}").into(),
        title: title.into(),
        detail: detail.into(),
        open,
        can_open: !beam.control_points.is_empty(),
        selected,
        editing: -1,
        ..Default::default()
    }
}

/// An angle being edited in place: its row, which angle, the text typed,
/// and whether the last try was refused.
#[derive(Clone, Debug, PartialEq)]
struct Editing {
    key: RowKey,
    angle: Angle,
    text: String,
    bad: bool,
}

/// The window's row for control point `point` of `beam`, with `editing`
/// when one of its angles is edited in place.
fn point_row(
    index: usize,
    beam: &Beam,
    point: &ControlPoint,
    open: bool,
    selected: bool,
    editing: Option<&Editing>,
) -> PlanRow {
    let title = point_title(point);
    let gantry = held_text(&point.gantry, |v| angle_text(*v));
    let collimator = held_text(&point.collimator, |v| angle_text(*v));
    let couch = held_text(&point.couch, |v| angle_text(*v));
    let mu = mu_text(point.cumulative_mu);
    let [x1, x2, y1, y2] = &point.jaws;
    let x = jaw_pair_text(x1, x2);
    let y = jaw_pair_text(y1, y2);
    let mlc = (mlc_text(point.mlc.value()), point.mlc.is_inherited());
    let jaw = |name: &str, held: &Held<f64>| spoken(name, &held_text(held, |v| mm_text(*v)));
    let accessible = [
        format!("Control point {}", or_absent(point.index.as_deref())),
        spoken("gantry", &gantry),
        spoken("collimator", &collimator),
        spoken("couch", &couch),
        format!("MU {mu}"),
        jaw("X1", x1),
        jaw("X2", x2),
        jaw("Y1", y1),
        jaw("Y2", y2),
        spoken("MLC", &mlc),
    ]
    .join(", ");
    PlanRow {
        index: index as i32,
        kind: PlanRowKind::Point,
        title: title.into(),
        detail: mlc.0.into(),
        mlc_inherited: mlc.1,
        open,
        can_open: point.mlc.value().is_some_and(|mlc| mlc.len() >= 2),
        selected,
        gantry: gantry.0.into(),
        gantry_inherited: gantry.1,
        collimator: collimator.0.into(),
        collimator_inherited: collimator.1,
        couch: couch.0.into(),
        couch_inherited: couch.1,
        mu: mu.into(),
        x: x.0.into(),
        x_inherited: x.1,
        y: y.0.into(),
        y_inherited: y.1,
        gantry_action: angle_action(beam, point, Angle::Gantry),
        collimator_action: angle_action(beam, point, Angle::Collimator),
        couch_action: angle_action(beam, point, Angle::Couch),
        editing: editing.map_or(-1, |editing| angle_field(editing.angle)),
        edit_text: editing
            .map(|editing| editing.text.clone())
            .unwrap_or_default()
            .into(),
        edit_bad: editing.is_some_and(|editing| editing.bad),
        accessible: accessible.into(),
    }
}

/// The window's row for one leaf pair.
fn leaf_row(index: usize, pair: usize, (a, b): (f64, f64), inherited: bool) -> PlanRow {
    let text = leaf_text(pair, a, b);
    PlanRow {
        index: index as i32,
        kind: PlanRowKind::Leaf,
        accessible: if inherited {
            format!("{text} (inherited)").into()
        } else {
            text.clone().into()
        },
        title: text.into(),
        mlc_inherited: inherited,
        editing: -1,
        ..Default::default()
    }
}

/// The view's state: the file shown and what it shows, what is open, the
/// rows the window draws and what each stands for, and the summary's fields.
pub struct PlanViewState {
    model: Rc<VecModel<PlanRow>>,
    fields: Rc<VecModel<PlanField>>,
    shown: Option<FileId>,
    content: Option<PlanContent>,
    open_beams: HashSet<usize>,
    open_mlcs: HashSet<(usize, usize)>,
    keys: Vec<RowKey>,
    selected: Option<RowKey>,
    subtitle: String,
    editing: Option<Editing>,
    message: String,
}

/// What a click on an angle of a control point row asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AngleClick {
    /// The angle is now edited in place.
    Edit,
    /// The arc dialog, for beam `beam` (its place in the plan) (5.9).
    Arc(usize),
}

impl Default for PlanViewState {
    fn default() -> Self {
        PlanViewState {
            model: Rc::new(VecModel::default()),
            fields: Rc::new(VecModel::default()),
            shown: None,
            content: None,
            open_beams: HashSet::new(),
            open_mlcs: HashSet::new(),
            keys: Vec::new(),
            selected: None,
            subtitle: String::new(),
            editing: None,
            message: String::new(),
        }
    }
}

impl PlanViewState {
    /// Nothing shown.
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows, for the window. The same model for the life of the state.
    pub fn model(&self) -> ModelRc<PlanRow> {
        ModelRc::from(self.model.clone())
    }

    /// The summary's fields, for the window. The same model for the life of
    /// the state.
    pub fn fields(&self) -> ModelRc<PlanField> {
        ModelRc::from(self.fields.clone())
    }

    /// Shows `content`, the plan of the file `file` as the workspace holds
    /// it now, or nothing, and selects the row that `selected`, the tag
    /// table's selected row, lies in. While the same file is shown, what is
    /// open stays open; another file starts with every beam closed.
    pub fn refresh(
        &mut self,
        file: Option<FileId>,
        content: Option<PlanContent>,
        selected: Option<&NodePath>,
    ) {
        if file != self.shown || content.is_none() {
            self.open_beams.clear();
            self.open_mlcs.clear();
            self.editing = None;
            self.message.clear();
        }
        self.shown = content.as_ref().and(file);
        self.subtitle = content.as_ref().map(subtitle_text).unwrap_or_default();
        let fields: Vec<PlanField> = match &content {
            Some(PlanContent::Summary(summary)) => summary_fields(summary)
                .into_iter()
                .map(|(label, value)| PlanField {
                    accessible: format!("{label}: {value}").into(),
                    label: label.into(),
                    value: value.into(),
                })
                .collect(),
            _ => Vec::new(),
        };
        if fields.len() == self.fields.row_count() {
            for (index, field) in fields.into_iter().enumerate() {
                if self.fields.row_data(index).as_ref() != Some(&field) {
                    self.fields.set_row_data(index, field);
                }
            }
        } else {
            self.fields.set_vec(fields);
        }
        self.content = content;
        // What is open must still be there.
        if let Some(PlanContent::Beams(plan)) = &self.content {
            let beams = &plan.beams;
            self.open_beams.retain(|b| *b < beams.len());
            self.open_mlcs.retain(|(b, p)| {
                beams
                    .get(*b)
                    .and_then(|beam| beam.control_points.get(*p))
                    .is_some_and(|point| point.mlc.value().is_some())
            });
        }
        // An angle edited in place must still be there to edit.
        if let Some(editing) = &self.editing
            && self.editable_point(editing.key, editing.angle).is_none()
        {
            self.editing = None;
            self.message.clear();
        }
        self.selected = selected.and_then(|node| self.hit(node));
        self.rebuild();
    }

    /// The beam of control point `key` of an open beam, when `angle` there
    /// is its own and can be clicked: the beam's place and what a click
    /// does.
    fn editable_point(&self, key: RowKey, angle: Angle) -> Option<(usize, AngleAction)> {
        let RowKey::Point(b, p) = key else {
            return None;
        };
        let Some(PlanContent::Beams(plan)) = &self.content else {
            return None;
        };
        if !self.open_beams.contains(&b) {
            return None;
        }
        let beam = plan.beams.get(b)?;
        let action = angle_action(beam, beam.control_points.get(p)?, angle);
        (action != AngleAction::None).then_some((b, action))
    }

    /// `angle` of row `index` was clicked: starts editing it in place, or,
    /// for the gantry angle of an arc beam, asks for the arc dialog. `None`
    /// when it cannot be edited: it is inherited or absent, or the row is
    /// not a control point. Another angle edited in place is given up.
    pub fn click_angle(&mut self, index: usize, angle: Angle) -> Option<AngleClick> {
        let key = *self.keys.get(index)?;
        let (beam, action) = self.editable_point(key, angle)?;
        if action == AngleAction::Arc {
            self.end_edit();
            return Some(AngleClick::Arc(beam));
        }
        let RowKey::Point(b, p) = key else {
            return None;
        };
        let value = self
            .point(b, p)
            .and_then(|point| angle.held(point).value().copied())?;
        self.editing = Some(Editing {
            key,
            angle,
            text: edit_start_text(value),
            bad: false,
        });
        self.message.clear();
        self.rebuild();
        Some(AngleClick::Edit)
    }

    /// The angle edited in place: its beam's place in the plan and which
    /// angle; `None` when none is.
    pub fn editing(&self) -> Option<(usize, Angle)> {
        match self.editing.as_ref()?.key {
            RowKey::Point(b, _) => Some((b, self.editing.as_ref()?.angle)),
            _ => None,
        }
    }

    /// The angle edited in place was refused, as `text`, because of
    /// `error`: it stays open, marked, with why.
    pub fn refuse_edit(&mut self, text: &str, error: &AngleError) {
        if let Some(editing) = &mut self.editing {
            editing.text = text.to_owned();
            editing.bad = true;
            self.message = error.to_string();
            self.rebuild();
        }
    }

    /// Stops editing an angle in place, made or given up.
    pub fn end_edit(&mut self) {
        if self.editing.take().is_some() || !self.message.is_empty() {
            self.message.clear();
            self.rebuild();
        }
    }

    /// Why the last angle edit was refused; empty when none was.
    pub fn angle_message(&self) -> &str {
        &self.message
    }

    /// Whether the view shows a summary rather than beams.
    pub fn is_summary(&self) -> bool {
        matches!(self.content, Some(PlanContent::Summary(_)))
    }

    /// The line under the title; empty with no plan.
    pub fn subtitle(&self) -> &str {
        &self.subtitle
    }

    /// The beam or control point that `node`, a tag-table row, lies in.
    fn hit(&self, node: &NodePath) -> Option<RowKey> {
        let Some(PlanContent::Beams(plan)) = &self.content else {
            return None;
        };
        let mut keys = Vec::new();
        let mut paths = Vec::new();
        for (b, beam) in plan.beams.iter().enumerate() {
            keys.push(RowKey::Beam(b));
            paths.push(vec![beam.path.clone()]);
            for (p, point) in beam.control_points.iter().enumerate() {
                keys.push(RowKey::Point(b, p));
                paths.push(vec![point.path.clone()]);
            }
        }
        row_for(&paths, node).map(|index| keys[index])
    }

    /// Selects the beam or control point that `selected`, the tag table's
    /// selected row, lies in, opening its beam when it is closed. Returns
    /// the row to scroll to when the selection moved to another row; `None`
    /// when it did not, or lies in no row.
    pub fn select(&mut self, selected: Option<&NodePath>) -> Option<usize> {
        let hit = selected.and_then(|node| self.hit(node));
        let mut moved = hit != self.selected;
        if let Some(RowKey::Point(b, _)) = hit
            && self.open_beams.insert(b)
        {
            moved = true;
            self.selected = hit;
            self.rebuild();
        } else if hit != self.selected {
            self.selected = hit;
            for index in 0..self.model.row_count() {
                let Some(mut row) = self.model.row_data(index) else {
                    continue;
                };
                let is_selected = self.keys.get(index).copied() == hit && hit.is_some();
                if row.selected != is_selected {
                    row.selected = is_selected;
                    self.model.set_row_data(index, row);
                }
            }
        }
        if !moved {
            return None;
        }
        self.keys.iter().position(|key| Some(*key) == hit)
    }

    /// Opens or closes row `index`: a beam's control points, or a control
    /// point's leaf pairs. A leaf row does nothing.
    pub fn toggle(&mut self, index: usize) {
        match self.keys.get(index) {
            Some(RowKey::Beam(b)) => {
                if !self.open_beams.remove(b) {
                    self.open_beams.insert(*b);
                }
            }
            Some(RowKey::Point(b, p)) => {
                let has_mlc = self.point(*b, *p).is_some_and(|p| p.mlc.value().is_some());
                if !self.open_mlcs.remove(&(*b, *p)) && has_mlc {
                    self.open_mlcs.insert((*b, *p));
                }
            }
            _ => return,
        }
        if let Some(editing) = &self.editing
            && self.editable_point(editing.key, editing.angle).is_none()
        {
            self.editing = None;
            self.message.clear();
        }
        self.rebuild();
    }

    /// The file shown, if any.
    pub fn shown(&self) -> Option<FileId> {
        self.shown
    }

    /// The tag-tree row that selecting row `index` selects: the beam's Beam
    /// Sequence item, or the control point's Control Point Sequence item. A
    /// leaf row has none.
    pub fn first_path(&self, index: usize) -> Option<NodePath> {
        let Some(PlanContent::Beams(plan)) = &self.content else {
            return None;
        };
        match self.keys.get(index)? {
            RowKey::Beam(b) => Some(plan.beams.get(*b)?.path.clone()),
            RowKey::Point(b, p) => Some(self.point(*b, *p)?.path.clone()),
            RowKey::Leaf(..) => None,
        }
    }

    /// Where row `index` is in the list, in px: its top and its height.
    pub fn row_span(&self, index: usize) -> Option<(f32, f32)> {
        let height = |key: &RowKey| match key {
            RowKey::Beam(_) => BEAM_ROW_HEIGHT,
            RowKey::Point(..) => POINT_ROW_HEIGHT,
            RowKey::Leaf(..) => LEAF_ROW_HEIGHT,
        };
        let key = self.keys.get(index)?;
        let top = self.keys[..index].iter().map(height).sum();
        Some((top, height(key)))
    }

    /// Control point `p` of beam `b`.
    fn point(&self, b: usize, p: usize) -> Option<&ControlPoint> {
        let Some(PlanContent::Beams(plan)) = &self.content else {
            return None;
        };
        plan.beams.get(b)?.control_points.get(p)
    }

    /// Builds the rows of what is open again, and refills the model: in
    /// place where the count is unchanged, so the list keeps its scroll
    /// position while an edit shows.
    fn rebuild(&mut self) {
        let mut keys = Vec::new();
        let mut rows = Vec::new();
        if let Some(PlanContent::Beams(plan)) = &self.content {
            for (b, beam) in plan.beams.iter().enumerate() {
                let open = self.open_beams.contains(&b);
                let key = RowKey::Beam(b);
                rows.push(beam_row(rows.len(), beam, open, self.selected == Some(key)));
                keys.push(key);
                if !open {
                    continue;
                }
                for (p, point) in beam.control_points.iter().enumerate() {
                    let mlc_open = self.open_mlcs.contains(&(b, p));
                    let key = RowKey::Point(b, p);
                    let editing = self.editing.as_ref().filter(|editing| editing.key == key);
                    rows.push(point_row(
                        rows.len(),
                        beam,
                        point,
                        mlc_open,
                        self.selected == Some(key),
                        editing,
                    ));
                    keys.push(key);
                    let Some(mlc) = point.mlc.value().filter(|_| mlc_open) else {
                        continue;
                    };
                    for (pair, leaves) in leaf_pairs(mlc).into_iter().enumerate() {
                        rows.push(leaf_row(rows.len(), pair, leaves, point.mlc.is_inherited()));
                        keys.push(RowKey::Leaf(b, p, pair));
                    }
                }
            }
        }
        self.keys = keys;
        if rows.len() == self.model.row_count() {
            for (index, row) in rows.into_iter().enumerate() {
                if self.model.row_data(index).as_ref() != Some(&row) {
                    self.model.set_row_data(index, row);
                }
            }
        } else {
            self.model.set_vec(rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::Part;

    fn beam_path(b: usize) -> NodePath {
        NodePath::top(Part::Body, 20, 0x300A_00B0)
            .item_at(b)
            .unwrap()
    }

    fn point_path(b: usize, p: usize) -> NodePath {
        beam_path(b)
            .element_at(6, 0x300A_0111)
            .unwrap()
            .item_at(p)
            .unwrap()
    }

    fn point(b: usize, p: usize, mlc: Held<Vec<f64>>) -> ControlPoint {
        ControlPoint {
            index: Some(p.to_string()),
            gantry: if p == 0 {
                Held::Own(181.0)
            } else {
                Held::Own(183.0)
            },
            collimator: if p == 0 {
                Held::Own(30.0)
            } else {
                Held::Inherited(30.0)
            },
            couch: Held::Absent,
            cumulative_mu: (p > 0).then_some(125.0),
            cumulative_weight: Some(if p > 0 { 0.5 } else { 0.0 }),
            jaws: [
                Held::Own(-50.0),
                Held::Own(50.0),
                Held::Inherited(-60.0),
                Held::Inherited(60.0),
            ],
            mlc,
            path: point_path(b, p),
        }
    }

    fn plan() -> BeamPlan {
        let mlc = vec![-10.0, -5.0, 0.0, 10.0, -5.0, 0.0];
        BeamPlan {
            label: Some("PHOTON".to_owned()),
            beams: vec![
                Beam {
                    number: Some("1".to_owned()),
                    name: Some("ARC1".to_owned()),
                    beam_type: Some("DYNAMIC".to_owned()),
                    radiation_type: Some("PHOTON".to_owned()),
                    meterset: Some(250.0),
                    sad: Some(1000.0),
                    rotation: Some("CW".to_owned()),
                    control_points: vec![
                        point(0, 0, Held::Own(mlc.clone())),
                        point(0, 1, Held::Inherited(mlc)),
                    ],
                    path: beam_path(0),
                    mlc: None,
                },
                Beam {
                    number: Some("2".to_owned()),
                    name: None,
                    beam_type: None,
                    radiation_type: Some("ELECTRON".to_owned()),
                    meterset: None,
                    sad: None,
                    rotation: None,
                    control_points: vec![point(1, 0, Held::Absent)],
                    path: beam_path(1),
                    mlc: None,
                },
            ],
        }
    }

    fn rows(state: &PlanViewState) -> Vec<PlanRow> {
        state.model().iter().collect()
    }

    fn titles(state: &PlanViewState) -> Vec<String> {
        rows(state).iter().map(|r| r.title.to_string()).collect()
    }

    #[test]
    fn numbers_are_formatted_by_the_documented_rules() {
        assert_eq!(angle_text(181.0), "181.0°");
        assert_eq!(angle_text(359.96), "360.0°");
        assert_eq!(mm_text(-12.5), "−12.5");
        assert_eq!(mm_text(-0.04), "0.0");
        assert_eq!(mm_text(14.0), "14.0");
        assert_eq!(mu_text(Some(13.966)), "13.97");
        assert_eq!(mu_text(Some(-0.001)), "0.00");
        assert_eq!(mu_text(None), "—");
        assert_eq!(fixed(-3.0, 0), "−3");
    }

    #[test]
    fn held_values_show_their_value_in_force_or_a_dash() {
        let angle = |v: &f64| angle_text(*v);
        assert_eq!(held_text(&Held::Own(30.0), angle), ("30.0°".into(), false));
        assert_eq!(
            held_text(&Held::Inherited(30.0), angle),
            ("30.0°".into(), true)
        );
        assert_eq!(held_text(&Held::Absent, angle), ("—".into(), false));
        assert_eq!(
            jaw_pair_text(&Held::Own(-50.0), &Held::Own(50.0)),
            ("−50.0 / 50.0".into(), false)
        );
        assert_eq!(
            jaw_pair_text(&Held::Inherited(-50.0), &Held::Inherited(50.0)),
            ("−50.0 / 50.0".into(), true)
        );
        assert_eq!(
            jaw_pair_text(&Held::Absent, &Held::Absent),
            ("— / —".into(), false)
        );
        assert_eq!(
            spoken("couch", &("0.0°".into(), true)),
            "couch 0.0° (inherited)"
        );
    }

    #[test]
    fn the_mlc_is_summarised_and_listed_by_pair() {
        let mlc = vec![-10.0, -5.0, 0.0, 10.0, -5.0, 0.0];
        assert_eq!(leaf_pairs(&mlc), [(-10.0, 10.0), (-5.0, -5.0), (0.0, 0.0)]);
        assert_eq!(mlc_text(Some(&mlc)), "3 pairs · 1 open");
        assert_eq!(mlc_text(Some(&vec![-1.0, 1.0])), "1 pair · 1 open");
        assert_eq!(mlc_text(None), "—");
        assert_eq!(leaf_text(6, -12.5, 14.0), "Pair 7 · A −12.5 · B 14.0");
    }

    #[test]
    fn beams_subtitles_and_summaries_read_their_values() {
        let plan = plan();
        assert_eq!(beam_title(&plan.beams[0]), "1 · ARC1");
        assert_eq!(
            beam_detail(&plan.beams[0]),
            "DYNAMIC · PHOTON · 250.00 MU · 2 control points"
        );
        assert_eq!(beam_title(&plan.beams[1]), "2 · —");
        assert_eq!(
            beam_detail(&plan.beams[1]),
            "— · ELECTRON · — · 1 control point"
        );
        assert_eq!(
            subtitle_text(&PlanContent::Beams(plan.clone())),
            "RTPLAN · PHOTON · 2 beams"
        );
        let unlabelled = BeamPlan {
            label: None,
            beams: vec![plan.beams[0].clone()],
        };
        assert_eq!(
            subtitle_text(&PlanContent::Beams(unlabelled)),
            "RTPLAN · 1 beam"
        );
        let ion = PlanSummary {
            label: Some("IONPLAN".to_owned()),
            scope: PlanScope::Ion,
            ion_beams: 2,
            application_setups: 0,
            sources: 0,
        };
        assert_eq!(
            subtitle_text(&PlanContent::Summary(ion.clone())),
            "RTPLAN · RT Ion Plan"
        );
        assert_eq!(
            summary_fields(&ion),
            [
                ("Plan label", "IONPLAN".to_owned()),
                ("Plan type", "RT Ion Plan".to_owned()),
                ("Ion beams", "2".to_owned()),
            ]
        );
        let brachy = PlanSummary {
            label: None,
            scope: PlanScope::Brachy,
            ion_beams: 0,
            application_setups: 2,
            sources: 1,
        };
        assert_eq!(
            summary_fields(&brachy),
            [
                ("Plan label", "—".to_owned()),
                ("Plan type", "Brachytherapy plan".to_owned()),
                ("Application setups", "2".to_owned()),
                ("Sources", "1".to_owned()),
            ]
        );
    }

    #[test]
    fn only_what_is_open_is_listed() {
        let mut state = PlanViewState::new();
        let model = state.model();
        state.refresh(Some(FileId(1)), Some(PlanContent::Beams(plan())), None);
        assert_eq!(titles(&state), ["1 · ARC1", "2 · —"]);
        assert!(!state.is_summary());
        assert_eq!(state.subtitle(), "RTPLAN · PHOTON · 2 beams");
        let beam = &rows(&state)[0];
        assert_eq!(beam.kind, PlanRowKind::Beam);
        assert!(beam.can_open && !beam.open);
        assert_eq!(
            beam.accessible,
            "Beam 1 · ARC1, DYNAMIC · PHOTON · 250.00 MU · 2 control points"
        );

        state.toggle(0);
        assert_eq!(titles(&state), ["1 · ARC1", "CP 0", "CP 1", "2 · —"]);
        let cp1 = &rows(&state)[2];
        assert_eq!(cp1.kind, PlanRowKind::Point);
        assert_eq!(
            (cp1.gantry.as_str(), cp1.gantry_inherited),
            ("183.0°", false)
        );
        assert_eq!(
            (cp1.collimator.as_str(), cp1.collimator_inherited),
            ("30.0°", true)
        );
        assert_eq!((cp1.couch.as_str(), cp1.couch_inherited), ("—", false));
        assert_eq!(cp1.mu, "125.00");
        assert_eq!((cp1.x.as_str(), cp1.x_inherited), ("−50.0 / 50.0", false));
        assert_eq!((cp1.y.as_str(), cp1.y_inherited), ("−60.0 / 60.0", true));
        assert_eq!(
            (cp1.detail.as_str(), cp1.mlc_inherited),
            ("3 pairs · 1 open", true)
        );
        assert_eq!(
            cp1.accessible,
            "Control point 1, gantry 183.0°, collimator 30.0° (inherited), couch —, \
             MU 125.00, X1 −50.0, X2 50.0, Y1 −60.0 (inherited), Y2 60.0 (inherited), \
             MLC 3 pairs · 1 open (inherited)"
        );
        assert_eq!(rows(&state)[1].mu, "—");

        // A control point's MLC opens to its pairs.
        state.toggle(2);
        assert_eq!(
            titles(&state),
            [
                "1 · ARC1",
                "CP 0",
                "CP 1",
                "Pair 1 · A −10.0 · B 10.0",
                "Pair 2 · A −5.0 · B −5.0",
                "Pair 3 · A 0.0 · B 0.0",
                "2 · —"
            ]
        );
        let leaf = &rows(&state)[3];
        assert_eq!(leaf.kind, PlanRowKind::Leaf);
        assert_eq!(leaf.accessible, "Pair 1 · A −10.0 · B 10.0 (inherited)");
        // A leaf row toggles nothing; a point with no MLC cannot open.
        state.toggle(3);
        assert_eq!(model.row_count(), 7);
        state.toggle(6);
        assert_eq!(model.row_count(), 8);
        assert!(!rows(&state)[7].can_open);
        state.toggle(7);
        assert_eq!(model.row_count(), 8);
        // Closing the beam hides its points and their pairs.
        state.toggle(0);
        assert_eq!(titles(&state), ["1 · ARC1", "2 · —", "CP 0"]);

        // Each row's span, for scrolling.
        assert_eq!(state.row_span(0), Some((0.0, BEAM_ROW_HEIGHT)));
        assert_eq!(
            state.row_span(2),
            Some((2.0 * BEAM_ROW_HEIGHT, POINT_ROW_HEIGHT))
        );
        assert_eq!(state.row_span(3), None);
    }

    #[test]
    fn the_same_file_keeps_what_is_open_and_another_does_not() {
        let mut state = PlanViewState::new();
        state.refresh(Some(FileId(1)), Some(PlanContent::Beams(plan())), None);
        state.toggle(0);
        state.toggle(1);
        assert_eq!(state.model().row_count(), 7);
        // A pending edit changes a value: refreshed in place, still open.
        let mut edited = plan();
        edited.beams[0].control_points[0].gantry = Held::Own(10.0);
        edited.beams[0].control_points[1].gantry = Held::Inherited(10.0);
        state.refresh(Some(FileId(1)), Some(PlanContent::Beams(edited)), None);
        let rows = rows(&state);
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[1].gantry, "10.0°");
        assert_eq!(
            (rows[5].gantry.as_str(), rows[5].gantry_inherited),
            ("10.0°", true)
        );
        // Another file: closed.
        state.refresh(Some(FileId(2)), Some(PlanContent::Beams(plan())), None);
        assert_eq!(titles(&state), ["1 · ARC1", "2 · —"]);
        // No plan: nothing.
        state.refresh(Some(FileId(2)), None, None);
        assert_eq!(state.model().row_count(), 0);
        assert_eq!(state.subtitle(), "");
        assert_eq!(state.first_path(0), None);
    }

    #[test]
    fn a_summary_lists_its_fields_and_no_rows() {
        let mut state = PlanViewState::new();
        let summary = PlanSummary {
            label: Some("BRACHY".to_owned()),
            scope: PlanScope::Brachy,
            ion_beams: 0,
            application_setups: 2,
            sources: 1,
        };
        state.refresh(Some(FileId(3)), Some(PlanContent::Summary(summary)), None);
        assert!(state.is_summary());
        assert_eq!(state.model().row_count(), 0);
        let fields: Vec<_> = state.fields().iter().collect();
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].label, "Plan label");
        assert_eq!(fields[0].value, "BRACHY");
        assert_eq!(fields[3].accessible, "Sources: 1");
        assert_eq!(state.select(Some(&beam_path(0))), None);
        state.refresh(Some(FileId(1)), Some(PlanContent::Beams(plan())), None);
        assert_eq!(state.fields().row_count(), 0);
    }

    #[test]
    fn selection_follows_the_tag_tree_and_opens_a_closed_beam() {
        let mut state = PlanViewState::new();
        state.refresh(Some(FileId(1)), Some(PlanContent::Beams(plan())), None);
        // The beam's item: its row, which is already in view.
        assert_eq!(state.select(Some(&beam_path(1))), Some(1));
        assert!(rows(&state)[1].selected);
        // The same again: nothing moves.
        assert_eq!(state.select(Some(&beam_path(1))), None);
        // A Gantry Angle inside a control point of the closed first beam.
        let angle = point_path(0, 1).element_at(2, 0x300A_011E).unwrap();
        assert_eq!(state.select(Some(&angle)), Some(2));
        let selected: Vec<bool> = rows(&state).iter().map(|r| r.selected).collect();
        assert_eq!(selected, [false, false, true, false]);
        // An element of the beam outside its control points: the beam.
        let name = beam_path(0).element_at(1, 0x300A_00C2).unwrap();
        assert_eq!(state.select(Some(&name)), Some(0));
        // A top-level row clears it.
        assert_eq!(
            state.select(Some(&NodePath::top(Part::Body, 0, 0x0008_0016))),
            None
        );
        assert!(rows(&state).iter().all(|r| !r.selected));
        // A refresh keeps the selection.
        state.refresh(
            Some(FileId(1)),
            Some(PlanContent::Beams(plan())),
            Some(&point_path(0, 0)),
        );
        assert!(rows(&state)[1].selected);
    }

    #[test]
    fn a_row_selects_its_item_and_a_leaf_none() {
        let mut state = PlanViewState::new();
        state.refresh(Some(FileId(1)), Some(PlanContent::Beams(plan())), None);
        state.toggle(0);
        state.toggle(1);
        assert_eq!(state.first_path(0), Some(beam_path(0)));
        assert_eq!(state.first_path(1), Some(point_path(0, 0)));
        assert_eq!(state.first_path(2), None);
        assert_eq!(state.first_path(6), Some(beam_path(1)));
        assert_eq!(state.first_path(99), None);
    }

    // @req-5.5 @req-5.9 @unit: an own angle is edited in place, an arc's
    // own gantry opens the arc dialog, and an inherited or absent angle
    // does nothing.
    #[test]
    fn each_angle_says_what_a_click_does() {
        let plan = plan();
        let arc = &plan.beams[0];
        let other = &plan.beams[1];
        assert!(arc.is_arc() && !other.is_arc());
        let first = &arc.control_points[0];
        let second = &arc.control_points[1];
        assert_eq!(angle_action(arc, first, Angle::Gantry), AngleAction::Arc);
        assert_eq!(
            angle_action(arc, first, Angle::Collimator),
            AngleAction::Edit
        );
        assert_eq!(angle_action(arc, first, Angle::Couch), AngleAction::None);
        // CP 1 holds its own gantry, and inherits its collimator.
        assert_eq!(angle_action(arc, second, Angle::Gantry), AngleAction::Arc);
        assert_eq!(
            angle_action(arc, second, Angle::Collimator),
            AngleAction::None
        );
        assert_eq!(
            angle_action(other, &other.control_points[0], Angle::Gantry),
            AngleAction::Edit
        );
        for angle in [Angle::Gantry, Angle::Collimator, Angle::Couch] {
            assert_eq!(field_angle(angle_field(angle)), Some(angle));
        }
        assert_eq!(field_angle(3), None);
        assert_eq!(field_angle(-1), None);
    }

    // @req-5.5 @unit
    #[test]
    fn an_angle_typed_in_place_is_a_number_with_or_without_degrees() {
        assert_eq!(parse_angle("90"), Ok(90.0));
        assert_eq!(parse_angle(" -45.5° "), Ok(-45.5));
        assert_eq!(parse_angle("370°"), Ok(370.0));
        for text in ["", "°", "ninety", "1e999", "90 deg"] {
            assert_eq!(parse_angle(text), Err(AngleError::BadAngle), "{text:?}");
        }
        assert_eq!(edit_start_text(181.0), "181");
        assert_eq!(edit_start_text(12.25), "12.25");
    }

    #[test]
    fn an_angle_is_edited_in_place_until_it_is_made_or_given_up() {
        let mut state = PlanViewState::new();
        state.refresh(Some(FileId(1)), Some(PlanContent::Beams(plan())), None);
        // A closed beam's rows are not there to click.
        assert_eq!(state.click_angle(1, Angle::Collimator), None);
        state.toggle(0);
        // CP 0's collimator: in place.
        assert_eq!(
            state.click_angle(1, Angle::Collimator),
            Some(AngleClick::Edit)
        );
        assert_eq!(state.editing(), Some((0, Angle::Collimator)));
        let row = &rows(&state)[1];
        assert_eq!(row.editing, 1);
        assert_eq!(row.edit_text, "30");
        assert!(!row.edit_bad);
        assert_eq!(rows(&state)[2].editing, -1);
        state.refuse_edit("abc", &AngleError::BadAngle);
        let row = &rows(&state)[1];
        assert!(row.edit_bad);
        assert_eq!(row.edit_text, "abc");
        assert_eq!(state.angle_message(), "Enter an angle in degrees.");
        // CP 1's collimator is inherited: nothing, and the edit stays.
        assert_eq!(state.click_angle(2, Angle::Collimator), None);
        assert_eq!(state.editing(), Some((0, Angle::Collimator)));
        // The arc's gantry asks for the dialog, and gives up the edit.
        assert_eq!(
            state.click_angle(2, Angle::Gantry),
            Some(AngleClick::Arc(0))
        );
        assert_eq!(state.editing(), None);
        assert_eq!(state.angle_message(), "");
        // Closing the beam gives up an edit in it.
        state.click_angle(1, Angle::Collimator);
        state.toggle(0);
        assert_eq!(state.editing(), None);
        // So does showing another file.
        state.toggle(0);
        state.click_angle(1, Angle::Collimator);
        state.refresh(Some(FileId(2)), Some(PlanContent::Beams(plan())), None);
        assert_eq!(state.editing(), None);
        state.toggle(0);
        state.click_angle(1, Angle::Collimator);
        state.end_edit();
        assert_eq!(state.editing(), None);
        assert!(rows(&state).iter().all(|row| row.editing == -1));
    }
}
