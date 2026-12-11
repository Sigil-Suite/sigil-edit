// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The linked crosshair of the three 2D views (requirement 11.2; Graphics
//! page): one patient point, which each view shows where its plane meets
//! it, as two dashed #DB8FDB lines through the whole view.
//!
//! Moving the crosshair in a view changes only that view's two
//! coordinates of the point and keeps the third ([`Crosshair::set_in`]),
//! so the other two views, whose planes pass through it, move to the same
//! patient point. The native view shows the slice nearest the point along
//! the normal ([`super::reformat::StackFrame::nearest_slice`]).

use super::reformat::ViewFrame;
use super::volume::{Vec3, add_scaled};

/// The crosshair's colour, #DB8FDB, red, green, blue.
pub const COLOUR: [u8; 3] = [0xDB, 0x8F, 0xDB];

/// The crosshair: a point in patient space, in mm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Crosshair {
    /// The point.
    pub point: Vec3,
}

impl Crosshair {
    /// The crosshair at `point`.
    pub fn at(point: Vec3) -> Crosshair {
        Crosshair { point }
    }

    /// Where it shows in the view of `frame`: mm across and down from the
    /// image's top-left corner.
    pub fn to_view(&self, frame: &ViewFrame) -> (f64, f64) {
        frame.to_view(self.point)
    }

    /// Puts it at `u`, `v` of the view of `frame`, changing only that
    /// view's two coordinates of the point.
    pub fn set_in(&mut self, frame: &ViewFrame, u: f64, v: f64) {
        let (now_u, now_v) = self.to_view(frame);
        self.move_in(frame, u - now_u, v - now_v);
    }

    /// Moves it by `du`, `dv` mm across and down the view of `frame`.
    pub fn move_in(&mut self, frame: &ViewFrame, du: f64, dv: f64) {
        self.point = add_scaled(add_scaled(self.point, frame.right, du), frame.down, dv);
    }
}

#[cfg(test)]
mod tests {
    use super::super::reformat::StackFrame;
    use super::super::volume::{Geometry, dot};
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn stack() -> StackFrame {
        let geometry = Geometry {
            rows: 8,
            columns: 10,
            row_direction: [1.0, 0.0, 0.0],
            column_direction: [0.0, 1.0, 0.0],
            pixel_spacing: [0.5, 1.0],
            half_thickness: 1.0,
        };
        let positions = (0..6).map(|i| [-4.0, -2.0, f64::from(i) * 2.0]).collect();
        StackFrame::new(&geometry, positions).unwrap()
    }

    #[test]
    fn setting_it_in_a_view_and_reading_it_back_round_trips() {
        let stack = stack();
        let mut crosshair = Crosshair::at(stack.centre(2));
        for view in 0..3 {
            let frame = stack.frame(view, 2, crosshair.point);
            crosshair.set_in(&frame, 3.25, 1.5);
            let (u, v) = crosshair.to_view(&frame);
            assert!(close(u, 3.25) && close(v, 1.5), "view {view}");
        }
    }

    // @req-11.2: moving it in any one view moves the other two to the same
    // patient point.
    #[test]
    fn moving_it_in_one_view_keeps_the_third_coordinate_and_the_others_follow() {
        let stack = stack();
        let start = stack.centre(2);
        for view in 0..3 {
            let mut crosshair = Crosshair::at(start);
            let frame = stack.frame(view, 2, crosshair.point);
            let normal = frame.normal();
            crosshair.set_in(&frame, 1.0, 2.0);
            assert!(
                close(dot(crosshair.point, normal), dot(start, normal)),
                "view {view} keeps its own depth"
            );
            // Each other view's plane passes through the new point, and
            // shows it where the point is.
            let slice = stack.nearest_slice(crosshair.point);
            for other in (0..3).filter(|other| *other != view) {
                let shown = stack.frame(other, slice, crosshair.point);
                let (u, v) = crosshair.to_view(&shown);
                let on_plane = shown.point(u, v);
                if other == 0 {
                    // The native view shows the nearest slice, on which
                    // the point lies when it is on a slice.
                    assert!(close(on_plane[0], crosshair.point[0]));
                    assert!(close(on_plane[1], crosshair.point[1]));
                } else {
                    for axis in 0..3 {
                        assert!(close(on_plane[axis], crosshair.point[axis]), "{other}");
                    }
                }
            }
        }
    }

    #[test]
    fn moving_it_by_a_step_moves_it_across_and_down_the_view() {
        let stack = stack();
        let frame = stack.reformat(1, stack.centre(0));
        let mut crosshair = Crosshair::at(stack.centre(0));
        let before = crosshair.to_view(&frame);
        crosshair.move_in(&frame, 1.0, -2.0);
        let after = crosshair.to_view(&frame);
        assert!(close(after.0 - before.0, 1.0) && close(after.1 - before.1, -2.0));
        // Down the coronal view is inferior: up 2 mm is 2 mm superior.
        assert!(close(crosshair.point[2] - stack.centre(0)[2], 2.0));
        assert_eq!(COLOUR, [219, 143, 219]);
    }
}
