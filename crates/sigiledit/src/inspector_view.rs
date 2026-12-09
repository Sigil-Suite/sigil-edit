// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which RT view the inspector shows above *Pending changes* (section 5),
//! and the selection rule its views share with the tag tree.
//!
//! The view follows the kind of the instance in the tag table, by its SOP
//! Class UID ([`sigiledit_model::rt::kind`]): the structure set view for an
//! RT Structure Set, the plan view for an RT Plan or RT Ion Plan, the dose
//! view for an RT Dose, and none for any other instance.
//!
//! A view's rows each stand for some items of the file. Selecting a row
//! selects its first item in the tag tree; selecting any row of the tag
//! tree inside one of a view row's items selects that view row
//! ([`row_for`]). The view's selection is never kept apart from the tag
//! table's, so the two cannot disagree.

use sigiledit_model::{NodePath, RtKind};

use crate::ui::InspectorView;

/// The view for the file in the tag table, by its RT kind
/// ([`sigiledit_model::rt::kind`]): the structure set view for an RT
/// Structure Set; the plan view for an RT Plan or RT Ion Plan; the dose
/// view for an RT Dose; for any other kind, or no RT object or no file,
/// none.
pub fn view_for(kind: Option<RtKind>) -> InspectorView {
    match kind {
        Some(RtKind::StructureSet) => InspectorView::StructureSet,
        Some(RtKind::Plan | RtKind::IonPlan) => InspectorView::Plan,
        Some(RtKind::Dose) => InspectorView::Dose,
        _ => InspectorView::None,
    }
}

/// The view row that `selected`, the tag table's selected row, lies in:
/// the row with a path `selected` is within, taking the deepest such path,
/// and the first row of those that tie. `None` when it lies in no row.
pub fn row_for(rows: &[Vec<NodePath>], selected: &NodePath) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (index, paths) in rows.iter().enumerate() {
        for path in paths.iter().filter(|path| selected.is_within(path)) {
            let depth = path.depth();
            if best.is_none_or(|(_, deepest)| depth > deepest) {
                best = Some((index, depth));
            }
        }
    }
    best.map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_model::Part;

    fn item(element: usize, tag: u32, index: usize) -> NodePath {
        NodePath::top(Part::Body, element, tag)
            .item_at(index)
            .unwrap()
    }

    #[test]
    fn a_row_inside_an_item_selects_its_view_row() {
        let rows = vec![
            vec![item(5, 0x3006_0020, 0), item(6, 0x3006_0039, 1)],
            vec![item(5, 0x3006_0020, 1), item(6, 0x3006_0039, 0)],
        ];
        // The item itself, and an element in it.
        assert_eq!(row_for(&rows, &rows[1][0]), Some(1));
        let name = rows[0][0].element_at(2, 0x3006_0026).unwrap();
        assert_eq!(row_for(&rows, &name), Some(0));
        let deep = rows[1][1]
            .element_at(1, 0x3006_0040)
            .unwrap()
            .item_at(3)
            .unwrap();
        assert_eq!(row_for(&rows, &deep), Some(1));
        // The sequence row, another element, or another part: none.
        assert_eq!(
            row_for(&rows, &NodePath::top(Part::Body, 5, 0x3006_0020)),
            None
        );
        assert_eq!(
            row_for(&rows, &NodePath::top(Part::Body, 0, 0x0008_0016)),
            None
        );
        let mut meta = rows[0][0].clone();
        meta.part = Part::Meta;
        assert_eq!(row_for(&rows, &meta), None);
        assert_eq!(row_for(&[], &rows[0][0]), None);
    }

    #[test]
    fn the_deepest_path_wins_and_the_first_row_on_a_tie() {
        let sequence = NodePath::top(Part::Body, 5, 0x300A_00B0);
        let beam = item(5, 0x300A_00B0, 0);
        let point = beam.element_at(3, 0x300A_0111).unwrap().item_at(1).unwrap();
        let angle = point.element_at(0, 0x300A_011E).unwrap();
        // A whole sequence, a beam, and a control point of the beam.
        let rows = vec![
            vec![sequence.clone()],
            vec![beam.clone()],
            vec![point.clone()],
        ];
        assert_eq!(row_for(&rows, &angle), Some(2));
        assert_eq!(row_for(&rows, &beam), Some(1));
        assert_eq!(row_for(&rows, &sequence), Some(0));
        // Two rows with one path: the first.
        let rows = vec![vec![beam.clone()], vec![beam.clone()]];
        assert_eq!(row_for(&rows, &angle), Some(0));
    }

    #[test]
    fn each_rt_kind_has_its_view_or_none() {
        assert_eq!(
            view_for(Some(RtKind::StructureSet)),
            InspectorView::StructureSet
        );
        assert_eq!(view_for(Some(RtKind::Plan)), InspectorView::Plan);
        assert_eq!(view_for(Some(RtKind::IonPlan)), InspectorView::Plan);
        assert_eq!(view_for(Some(RtKind::Dose)), InspectorView::Dose);
        assert_eq!(view_for(Some(RtKind::Registration)), InspectorView::None);
        assert_eq!(view_for(None), InspectorView::None);
    }
}
