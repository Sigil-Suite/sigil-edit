// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An RT Plan's beams on the 2D views (SE-75a), as pure rules: which beams
//! show, which is selected, and what each draws on a view's plane.
//!
//! - [`BeamSelection`]: the beam selected, and its control point: F15's one
//!   selection of a beam. The views draw that control point's geometry.
//! - [`BeamLayers`]: for the plan shown on a series, whether beams show at
//!   all, whether each shows, and which is selected. Every beam shows when
//!   a plan is first shown, and nothing is selected. The choices are kept
//!   for the session, in memory only, while the same plan is shown, across
//!   edits to it; another plan starts afresh. Nothing is drawn on a series
//!   of another Frame of Reference.
//! - [`beam_marks`]: what one beam draws on a plane ([`ViewFrame`], any
//!   plane, an oblique one included), in the view's mm: where its central
//!   axis crosses the plane ([`Mark::Crossing`]); or, when the axis lies in
//!   the plane or crosses it nowhere between the source and as far past the
//!   isocentre, the axis put onto the plane, cut to the view
//!   ([`Mark::Axis`]); and always its isocentre put onto the plane, with
//!   whether it lies on it ([`Mark::Isocentre`]).
//!
//! Nothing here changes a file, and nothing is written anywhere.

use super::beam_geometry::{BeamGeometry, PlanBeam};
use super::contours::ViewPoint;
use super::reformat::ViewFrame;
use super::volume::{dot, sub};
use crate::FileId;

/// The beam selected, by its place in the plan's Beam Sequence, and the
/// control point the views draw, by its place in the beam's Control Point
/// Sequence, both from 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BeamSelection {
    /// The beam.
    pub beam: usize,
    /// Its control point.
    pub control_point: usize,
}

/// One beam to draw: its place in the plan, its geometry at the control
/// point drawn, and whether it is the beam selected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnBeam<'a> {
    /// Its place in the Beam Sequence, from 0.
    pub beam: usize,
    /// The control point drawn.
    pub control_point: usize,
    /// Its geometry there.
    pub geometry: &'a BeamGeometry,
    /// Whether it is the beam selected.
    pub selected: bool,
}

/// The beams' show/hide and selection state: see the module description.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BeamLayers {
    /// The plan shown, if any.
    plan: Option<FileId>,
    /// Whether beams may be drawn on the series.
    enabled: bool,
    /// Whether beams show at all: the toolbar's toggle.
    shown: bool,
    /// Whether each beam shows, in the Beam Sequence's order.
    visible: Vec<bool>,
    /// The beam selected, if any.
    selection: Option<BeamSelection>,
}

impl BeamLayers {
    /// No plan shown.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows the plan `plan`, of `beams` beams, `enabled` when it may be
    /// drawn on the series. The same plan keeps whether beams show, each
    /// beam's choice where it is still there and the selection while its
    /// beam is and beams may be drawn; another plan starts afresh, every
    /// beam shown and none selected.
    pub fn show(&mut self, plan: FileId, beams: usize, enabled: bool) {
        if self.plan == Some(plan) {
            self.visible.resize(beams, true);
            if self.selection.is_some_and(|s| s.beam >= beams) {
                self.selection = None;
            }
        } else {
            *self = BeamLayers {
                plan: Some(plan),
                enabled,
                shown: true,
                visible: vec![true; beams],
                selection: None,
            };
        }
        self.enabled = enabled;
        if !enabled {
            self.selection = None;
        }
    }

    /// Shows no plan; the next one shown starts afresh.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The plan shown, if any.
    pub fn plan(&self) -> Option<FileId> {
        self.plan
    }

    /// Whether beams may be drawn on the series: a plan is shown and shares
    /// its Frame of Reference.
    pub fn enabled(&self) -> bool {
        self.plan.is_some() && self.enabled
    }

    /// Whether beams show at all.
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// How many beams it has.
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    /// Whether beam `index` shows, when beams show.
    pub fn visible(&self, index: usize) -> bool {
        self.visible.get(index).copied().unwrap_or(false)
    }

    /// The beam selected, if any.
    pub fn selection(&self) -> Option<BeamSelection> {
        self.selection
    }

    /// Shows beams if hidden, else hides them. Gives whether it changed:
    /// never while beams are not enabled.
    pub fn toggle_shown(&mut self) -> bool {
        if !self.enabled() {
            return false;
        }
        self.shown = !self.shown;
        true
    }

    /// Shows beam `index` if hidden, else hides it. Gives whether it
    /// changed: never while beams are not enabled.
    pub fn toggle_visible(&mut self, index: usize) -> bool {
        let enabled = self.enabled();
        match self.visible.get_mut(index) {
            Some(visible) if enabled => {
                *visible = !*visible;
                true
            }
            _ => false,
        }
    }

    /// Selects `selection`, or nothing. A beam the plan does not have, or
    /// any beam while beams are not enabled, selects nothing. Gives whether
    /// the selection changed.
    pub fn select(&mut self, selection: Option<BeamSelection>) -> bool {
        let selection = selection.filter(|s| self.enabled() && s.beam < self.len());
        let changed = self.selection != selection;
        self.selection = selection;
        changed
    }

    /// What to draw of `beams`, the plan's as it is now, in its order: each
    /// beam shown that has a geometry, at the selected control point for
    /// the beam selected, else at its first control point with one (see
    /// [`PlanBeam::drawn_point`]). Nothing while beams are hidden or not
    /// enabled.
    pub fn drawn<'a>(&self, beams: &'a [PlanBeam]) -> Vec<DrawnBeam<'a>> {
        if !self.enabled() || !self.shown {
            return Vec::new();
        }
        beams
            .iter()
            .enumerate()
            .filter(|(index, _)| self.visible(*index))
            .filter_map(|(index, beam)| {
                let selected = self.selection.filter(|s| s.beam == index);
                let (control_point, geometry) =
                    beam.drawn_point(selected.map(|s| s.control_point))?;
                Some(DrawnBeam {
                    beam: index,
                    control_point,
                    geometry,
                    selected: selected.is_some(),
                })
            })
            .collect()
    }

    /// Whether any of `beams`, the plan's as it is now, has a geometry to
    /// draw while beams are enabled: at the selected control point for the
    /// beam selected, else at its first with one, as [`BeamLayers::drawn`]
    /// picks it. Whether each beam is shown is not asked: a hidden beam can
    /// be shown again. False for a plan none of whose beams has a gantry
    /// angle, a couch angle and an isocentre in force, which draws nothing.
    pub fn has_geometry(&self, beams: &[PlanBeam]) -> bool {
        self.enabled()
            && beams.iter().enumerate().any(|(index, beam)| {
                let selected = self.selection.filter(|s| s.beam == index);
                beam.drawn_point(selected.map(|s| s.control_point))
                    .is_some()
            })
    }
}

/// One thing a beam draws on a view, in the view's mm from its image's
/// top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// Where the central axis crosses the plane.
    Crossing {
        /// The point.
        at: ViewPoint,
    },
    /// The central axis put onto the plane, from the source's side to past
    /// the isocentre, cut to the view.
    Axis {
        /// Its end towards the source.
        from: ViewPoint,
        /// Its end past the isocentre.
        to: ViewPoint,
        /// Whether the axis lies in the plane, within the tolerance; else
        /// it runs alongside it, crossing it nowhere.
        on_plane: bool,
    },
    /// The isocentre put onto the plane.
    Isocentre {
        /// The point.
        at: ViewPoint,
        /// Whether it lies on the plane, within the tolerance.
        on_plane: bool,
    },
}

/// What the beam of `geometry` draws on `plane`, a point being on it within
/// `tolerance` mm: see the module description. The axis runs from the
/// source to the Source-Axis Distance past the isocentre.
pub fn beam_marks(plane: &ViewFrame, geometry: &BeamGeometry, tolerance: f64) -> Vec<Mark> {
    let normal = plane.normal();
    let height = |point| dot(sub(point, plane.origin), normal);
    let source = geometry.source;
    let far = geometry.along(2.0 * geometry.sad);
    let (from, to) = (height(source), height(far));
    let mut marks = Vec::new();
    let in_plane = from.abs() <= tolerance && to.abs() <= tolerance;
    // Crossed between the source and the far end: the heights differ in
    // sign, or one is 0.
    let crossed = !in_plane && from * to <= 0.0 && from != to;
    if crossed {
        let t = from / (from - to);
        let at = plane.to_view(geometry.along(t * 2.0 * geometry.sad));
        if inside(plane, at) {
            marks.push(Mark::Crossing { at });
        }
    } else if let Some((from, to)) = clip(plane, plane.to_view(source), plane.to_view(far)) {
        marks.push(Mark::Axis {
            from,
            to,
            on_plane: in_plane,
        });
    }
    marks.push(Mark::Isocentre {
        at: plane.to_view(geometry.isocentre),
        on_plane: height(geometry.isocentre).abs() <= tolerance,
    });
    marks
}

/// Whether `at` is within `plane`'s view.
fn inside(plane: &ViewFrame, (u, v): ViewPoint) -> bool {
    (0.0..=plane.size[0]).contains(&u) && (0.0..=plane.size[1]).contains(&v)
}

/// The part of the segment from `a` to `b` within `plane`'s view; `None`
/// when none is, or it is a point.
fn clip(plane: &ViewFrame, a: ViewPoint, b: ViewPoint) -> Option<(ViewPoint, ViewPoint)> {
    let (du, dv) = (b.0 - a.0, b.1 - a.1);
    if du.hypot(dv) < 1e-9 {
        return None;
    }
    // Liang–Barsky: each edge of the view cuts the run of t from 0 to 1.
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-du, a.0),
        (du, plane.size[0] - a.0),
        (-dv, a.1),
        (dv, plane.size[1] - a.1),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                low = low.max(t);
            } else {
                high = high.min(t);
            }
        }
    }
    if low >= high {
        return None;
    }
    let at = |t: f64| (a.0 + du * t, a.1 + dv * t);
    Some((at(low), at(high)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::beam_geometry::tests::{plan_file, point};
    use crate::graphics::beam_geometry::{
        Angles, DEFAULT_SAD, PatientPosition, beam_geometry, plan_beams,
    };
    use crate::graphics::volume::{Vec3, normalize};

    /// A plane through the origin, 400 mm square, centred on it: `right`
    /// across and `down` down.
    fn plane(right: Vec3, down: Vec3) -> ViewFrame {
        let origin = [
            -200.0 * (right[0] + down[0]),
            -200.0 * (right[1] + down[1]),
            -200.0 * (right[2] + down[2]),
        ];
        ViewFrame {
            origin,
            right,
            down,
            size: [400.0, 400.0],
        }
    }

    /// The axial plane: x across, y down, as the Axial view of an HFS CT.
    fn axial() -> ViewFrame {
        plane([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
    }

    /// The coronal plane: x across, z up.
    fn coronal() -> ViewFrame {
        plane([1.0, 0.0, 0.0], [0.0, 0.0, -1.0])
    }

    /// The sagittal plane: y across, z up.
    fn sagittal() -> ViewFrame {
        plane([0.0, 1.0, 0.0], [0.0, 0.0, -1.0])
    }

    fn beam(gantry: f64, couch: f64, isocentre: Vec3) -> BeamGeometry {
        beam_geometry(
            Angles {
                gantry,
                collimator: 0.0,
                couch,
            },
            isocentre,
            DEFAULT_SAD,
            PatientPosition::Hfs,
        )
    }

    fn near(a: ViewPoint, b: ViewPoint) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn a_coplanar_beam_lies_in_the_axial_plane_and_crosses_the_others() {
        // Gantry 90: from the patient's Left, along − x, through (0, 0, 0).
        let geometry = beam(90.0, 0.0, [0.0; 3]);
        let marks = beam_marks(&axial(), &geometry, 1.0);
        let [
            Mark::Axis { from, to, on_plane },
            Mark::Isocentre {
                at,
                on_plane: iso_on,
            },
        ] = marks.as_slice()
        else {
            panic!("an axis and the isocentre: {marks:?}");
        };
        assert!(*on_plane && *iso_on);
        // From the right edge (the source's side, + x) across to the left.
        assert!(near(*from, (400.0, 200.0)), "{from:?}");
        assert!(near(*to, (0.0, 200.0)), "{to:?}");
        assert!(near(*at, (200.0, 200.0)));
        // The coronal plane holds it too.
        let marks = beam_marks(&coronal(), &geometry, 1.0);
        assert!(matches!(marks[0], Mark::Axis { on_plane: true, .. }));
        // The sagittal plane is crossed at the isocentre.
        let marks = beam_marks(&sagittal(), &geometry, 1.0);
        let Mark::Crossing { at } = marks[0] else {
            panic!("a crossing: {marks:?}");
        };
        assert!(near(at, (200.0, 200.0)));
        // Gantry 0 lies in the axial and sagittal planes, and crosses the
        // coronal at the isocentre.
        let geometry = beam(0.0, 0.0, [0.0; 3]);
        let marks = beam_marks(&sagittal(), &geometry, 1.0);
        let Mark::Axis { from, to, .. } = marks[0] else {
            panic!("an axis: {marks:?}");
        };
        // From the Anterior (− y, left of the view) to the Posterior.
        assert!(near(from, (0.0, 200.0)) && near(to, (400.0, 200.0)));
        assert!(matches!(
            beam_marks(&coronal(), &geometry, 1.0)[0],
            Mark::Crossing { .. }
        ));
    }

    #[test]
    fn an_oblique_beam_crosses_where_its_axis_meets_the_plane() {
        // Gantry 45 through (0, 0, 0) crosses the coronal plane y = 50 at
        // x = −50: it runs from Anterior-Left to Posterior-Right.
        let geometry = beam(45.0, 0.0, [0.0; 3]);
        let mut coronal = coronal();
        coronal.origin[1] = 50.0;
        let marks = beam_marks(&coronal, &geometry, 1.0);
        let [Mark::Crossing { at }, Mark::Isocentre { on_plane, .. }] = marks.as_slice() else {
            panic!("a crossing and the isocentre: {marks:?}");
        };
        assert!(near(*at, (150.0, 200.0)), "{at:?}");
        assert!(!on_plane, "the isocentre is 50 mm off the plane: hollow");
    }

    #[test]
    fn the_isocentre_is_hollow_off_the_plane_and_a_beam_alongside_is_projected() {
        // An axial slice 30 mm above the isocentre: a coplanar beam runs
        // alongside it, crossing it nowhere.
        let geometry = beam(90.0, 0.0, [0.0, 0.0, -30.0]);
        let marks = beam_marks(&axial(), &geometry, 1.5);
        let [
            Mark::Axis { on_plane, .. },
            Mark::Isocentre {
                at,
                on_plane: iso_on,
            },
        ] = marks.as_slice()
        else {
            panic!("{marks:?}");
        };
        assert!(!on_plane && !iso_on);
        assert!(near(*at, (200.0, 200.0)), "put onto the plane");
        // Within the tolerance it is on the plane.
        let marks = beam_marks(&axial(), &beam(90.0, 0.0, [0.0, 0.0, -1.0]), 1.5);
        assert!(matches!(marks[0], Mark::Axis { on_plane: true, .. }));
        assert!(matches!(marks[1], Mark::Isocentre { on_plane: true, .. }));
    }

    #[test]
    fn a_crossing_or_axis_outside_the_view_is_left_out() {
        // Gantry 0, isocentre 300 mm to the patient's Left: it crosses the
        // coronal plane outside the view.
        let geometry = beam(0.0, 0.0, [300.0, 0.0, 0.0]);
        let marks = beam_marks(&coronal(), &geometry, 1.0);
        assert!(
            matches!(marks.as_slice(), [Mark::Isocentre { .. }]),
            "{marks:?}"
        );
        // Gantry 90, 300 mm Posterior: alongside the axial view, outside it.
        let geometry = beam(90.0, 0.0, [0.0, 300.0, 0.0]);
        let marks = beam_marks(&axial(), &geometry, 1.0);
        assert!(
            matches!(marks.as_slice(), [Mark::Isocentre { .. }]),
            "{marks:?}"
        );
    }

    #[test]
    fn a_general_plane_works_as_an_oblique_view_will() {
        // A plane holding the z axis and the direction (1, 1, 0), at 45° to
        // the axial view's axes.
        let right = normalize([1.0, 1.0, 0.0]);
        let down = [0.0, 0.0, -1.0];
        let oblique = plane(right, down);
        // Gantry 135: the source is Posterior-Left, (1, 1, 0) / √2 · SAD.
        let geometry = beam(135.0, 0.0, [0.0; 3]);
        let marks = beam_marks(&oblique, &geometry, 1.0);
        let Mark::Axis { from, to, on_plane } = marks[0] else {
            panic!("{marks:?}");
        };
        assert!(on_plane);
        assert!(
            near(from, (400.0, 200.0)) && near(to, (0.0, 200.0)),
            "{from:?} {to:?}"
        );
        // Gantry 45 crosses it at the isocentre, at right angles.
        let marks = beam_marks(&oblique, &beam(45.0, 0.0, [0.0; 3]), 1.0);
        let Mark::Crossing { at } = marks[0] else {
            panic!("{marks:?}");
        };
        assert!(near(at, (200.0, 200.0)));
    }

    #[test]
    fn a_couch_turn_tilts_the_axis_out_of_the_axial_plane() {
        // Gantry 90 at couch 90 runs along z: it crosses the axial plane.
        let marks = beam_marks(&axial(), &beam(90.0, 90.0, [0.0; 3]), 1.0);
        assert!(matches!(marks[0], Mark::Crossing { .. }), "{marks:?}");
        // And lies in the coronal and sagittal planes.
        let marks = beam_marks(&sagittal(), &beam(90.0, 90.0, [0.0; 3]), 1.0);
        let Mark::Axis { from, to, .. } = marks[0] else {
            panic!("{marks:?}");
        };
        // From the feet (the bottom of the view) up.
        assert!(
            near(from, (200.0, 400.0)) && near(to, (200.0, 0.0)),
            "{from:?} {to:?}"
        );
    }

    fn arc() -> Vec<PlanBeam> {
        plan_beams(&plan_file(vec![
            (
                "ARC",
                vec![
                    point(Some("0"), None, Some("0"), Some("0\\0\\0")),
                    point(Some("90"), None, None, None),
                ],
            ),
            (
                "STATIC",
                vec![point(Some("180"), None, Some("0"), Some("0\\0\\0"))],
            ),
        ]))
    }

    #[test]
    fn the_drawing_follows_the_selected_control_point() {
        let beams = arc();
        let mut layers = BeamLayers::new();
        layers.show(FileId(1), beams.len(), true);
        let marks = |layers: &BeamLayers| {
            layers
                .drawn(&beams)
                .iter()
                .map(|drawn| beam_marks(&sagittal(), drawn.geometry, 1.0))
                .collect::<Vec<_>>()
        };
        // Nothing selected: each beam at its first control point. Gantry
        // 0 lies in the sagittal plane.
        let before = marks(&layers);
        assert!(matches!(before[0][0], Mark::Axis { .. }));
        assert!(layers.select(Some(BeamSelection {
            beam: 0,
            control_point: 1,
        })));
        let drawn = layers.drawn(&beams);
        assert_eq!((drawn[0].control_point, drawn[0].selected), (1, true));
        assert_eq!((drawn[1].control_point, drawn[1].selected), (0, false));
        // Gantry 90 crosses the sagittal plane.
        let after = marks(&layers);
        assert!(matches!(after[0][0], Mark::Crossing { .. }), "{after:?}");
        assert_ne!(before[0], after[0]);
        assert_eq!(before[1], after[1], "the other beam is as it was");
    }

    // Story 845: a plan whose beams have no geometry has nothing to draw,
    // which the views' dimming asks; one with a geometry at the control
    // point drawn has, shown or hidden.
    #[test]
    fn a_plan_has_geometry_only_when_a_beam_has_one_to_draw() {
        // No couch angle or isocentre anywhere: no geometry.
        let bare = plan_beams(&plan_file(vec![
            ("B1", vec![point(Some("0"), None, None, None)]),
            ("B2", vec![point(Some("90"), None, None, None)]),
        ]));
        assert!(bare.iter().all(|beam| beam.drawn_point(None).is_none()));
        let mut layers = BeamLayers::new();
        layers.show(FileId(1), bare.len(), true);
        assert!(!layers.has_geometry(&bare));
        layers.select(Some(BeamSelection {
            beam: 1,
            control_point: 0,
        }));
        assert!(!layers.has_geometry(&bare), "nor at the one selected");

        let beams = arc();
        let mut layers = BeamLayers::new();
        layers.show(FileId(1), beams.len(), true);
        assert!(layers.has_geometry(&beams));
        layers.select(Some(BeamSelection {
            beam: 0,
            control_point: 1,
        }));
        assert!(layers.has_geometry(&beams), "at the control point selected");
        layers.toggle_shown();
        assert!(layers.has_geometry(&beams), "hidden beams can be shown");
        // Another Frame of Reference: nothing is drawn.
        layers.show(FileId(1), beams.len(), false);
        assert!(!layers.has_geometry(&beams));
        assert!(!BeamLayers::new().has_geometry(&beams), "no plan shown");
    }

    #[test]
    fn beams_hide_one_by_one_or_all_at_once() {
        let beams = arc();
        let mut layers = BeamLayers::new();
        assert!(!layers.enabled() && layers.drawn(&beams).is_empty());
        layers.show(FileId(1), 2, true);
        assert!(layers.enabled() && layers.shown());
        assert_eq!(layers.len(), 2);
        assert!(layers.visible(0) && layers.visible(1) && !layers.visible(2));
        assert!(layers.toggle_visible(1));
        let shown: Vec<usize> = layers.drawn(&beams).iter().map(|d| d.beam).collect();
        assert_eq!(shown, [0]);
        assert!(layers.toggle_shown());
        assert!(!layers.shown() && layers.drawn(&beams).is_empty());
        assert!(layers.toggle_shown());
        assert_eq!(layers.drawn(&beams).len(), 1);
        assert!(!layers.toggle_visible(5), "no such beam");
        assert!(!layers.select(Some(BeamSelection {
            beam: 5,
            control_point: 0
        })));
    }

    #[test]
    fn another_frame_of_reference_draws_nothing_and_takes_no_clicks() {
        let beams = arc();
        let mut layers = BeamLayers::new();
        layers.select(Some(BeamSelection::default()));
        layers.show(FileId(1), 2, false);
        assert!(!layers.enabled());
        assert_eq!(layers.selection(), None, "not drawn, so not selected");
        assert!(layers.drawn(&beams).is_empty());
        assert!(!layers.toggle_shown() && !layers.toggle_visible(0));
        assert!(!layers.select(Some(BeamSelection::default())));
        layers.show(FileId(1), 2, true);
        assert_eq!(layers.drawn(&beams).len(), 2);
    }

    #[test]
    fn choices_survive_the_same_plan_and_reset_for_another() {
        let mut layers = BeamLayers::new();
        layers.show(FileId(1), 2, true);
        layers.toggle_visible(0);
        layers.toggle_shown();
        layers.select(Some(BeamSelection {
            beam: 1,
            control_point: 0,
        }));
        // The same plan after an edit: kept.
        layers.show(FileId(1), 2, true);
        assert!(!layers.visible(0) && !layers.shown());
        assert_eq!(layers.selection().map(|s| s.beam), Some(1));
        // A beam removed: the selection of it goes.
        layers.show(FileId(1), 1, true);
        assert_eq!(layers.selection(), None);
        assert!(!layers.visible(0));
        // A beam added starts shown.
        layers.show(FileId(1), 2, true);
        assert!(layers.visible(1));
        // Another plan: afresh.
        layers.show(FileId(2), 2, true);
        assert_eq!(layers.plan(), Some(FileId(2)));
        assert!(layers.visible(0) && layers.shown());
        layers.clear();
        assert_eq!(layers.plan(), None);
        assert!(layers.is_empty() && !layers.enabled());
    }
}
