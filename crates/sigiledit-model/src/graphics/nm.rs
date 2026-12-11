// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An NM image's frames by detector, energy window and gate (requirement
//! 1.19; Graphics edge cases page, NM multi-frame).
//!
//! An NM image is one multi-frame file. Its Frame Increment Pointer
//! (0028,0009) names the vectors that say, frame by frame, which detector
//! (Detector Vector, 0054,0020), energy window (Energy Window Vector,
//! 0054,0010) and gate (Time Slot Vector, 0054,0070) each frame is. A
//! vector the pointer does not name, or one too short, counts as 1 for
//! every frame; with no Time Slot Vector the image is not gated, and its
//! gate selector shows *–*. The R-R Interval Vector (0054,0060) is not
//! told apart: frames of one time slot in different R-R intervals share a
//! gate, and the first of them is shown.

/// (0054,0010) Energy Window Vector.
pub const ENERGY_WINDOW_VECTOR: u32 = 0x0054_0010;
/// (0054,0020) Detector Vector.
pub const DETECTOR_VECTOR: u32 = 0x0054_0020;
/// (0054,0070) Time Slot Vector.
pub const TIME_SLOT_VECTOR: u32 = 0x0054_0070;

/// What one frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NmFrame {
    /// Its detector, from 1.
    pub detector: u16,
    /// Its energy window, from 1.
    pub energy_window: u16,
    /// Its gate (time slot), from 1; `None` when the image is not gated.
    pub gate: Option<u16>,
}

/// Every frame of an NM image, in frame order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NmFrames {
    /// The frames.
    pub frames: Vec<NmFrame>,
}

impl NmFrames {
    /// The frames of an image of `count` frames whose Frame Increment
    /// Pointer names `pointer`, with `vector(tag)` giving each vector's
    /// values.
    pub fn new(count: usize, pointer: &[u32], vector: impl Fn(u32) -> Option<Vec<u16>>) -> Self {
        let read = |tag: u32| -> Option<Vec<u16>> {
            pointer
                .contains(&tag)
                .then(|| vector(tag))
                .flatten()
                .filter(|values| values.len() >= count)
        };
        let detectors = read(DETECTOR_VECTOR);
        let windows = read(ENERGY_WINDOW_VECTOR);
        let gates = read(TIME_SLOT_VECTOR);
        let at = |values: &Option<Vec<u16>>, frame: usize| {
            values.as_ref().map_or(1, |values| values[frame])
        };
        NmFrames {
            frames: (0..count)
                .map(|frame| NmFrame {
                    detector: at(&detectors, frame),
                    energy_window: at(&windows, frame),
                    gate: gates.as_ref().map(|gates| gates[frame]),
                })
                .collect(),
        }
    }

    /// How many frames there are.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Whether the image is gated.
    pub fn gated(&self) -> bool {
        self.frames.iter().any(|frame| frame.gate.is_some())
    }

    fn distinct(&self, value: impl Fn(&NmFrame) -> Option<u16>) -> Vec<u16> {
        let mut values: Vec<u16> = self.frames.iter().filter_map(value).collect();
        values.sort_unstable();
        values.dedup();
        values
    }

    /// The detectors, for the first selector, ascending.
    pub fn detectors(&self) -> Vec<u16> {
        self.distinct(|frame| Some(frame.detector))
    }

    /// The energy windows, for the second selector, ascending.
    pub fn energy_windows(&self) -> Vec<u16> {
        self.distinct(|frame| Some(frame.energy_window))
    }

    /// The gates, for the third selector, ascending; none when not gated.
    pub fn gates(&self) -> Vec<u16> {
        self.distinct(|frame| frame.gate)
    }

    /// The first frame of `detector`, `energy_window` and `gate`, if any.
    pub fn frame_for(&self, detector: u16, energy_window: u16, gate: Option<u16>) -> Option<usize> {
        self.frames.iter().position(|frame| {
            frame.detector == detector && frame.energy_window == energy_window && frame.gate == gate
        })
    }

    /// The frame chosen when one selector changes: the frame with every
    /// selector as asked, else the first with the changed one as asked.
    pub fn choose(&self, current: usize, selector: NmSelector, value: u16) -> Option<usize> {
        let mut wanted = *self.frames.get(current)?;
        match selector {
            NmSelector::Detector => wanted.detector = value,
            NmSelector::EnergyWindow => wanted.energy_window = value,
            NmSelector::Gate => wanted.gate = Some(value),
        }
        self.frame_for(wanted.detector, wanted.energy_window, wanted.gate)
            .or_else(|| {
                self.frames.iter().position(|frame| match selector {
                    NmSelector::Detector => frame.detector == value,
                    NmSelector::EnergyWindow => frame.energy_window == value,
                    NmSelector::Gate => frame.gate == Some(value),
                })
            })
    }

    /// The chip: *Detector 1 · Energy window 1 · Gate 1 · Frame 12 / 64*,
    /// counted from 1; *Gate –* when not gated.
    pub fn chip(&self, frame: usize) -> String {
        let Some(shown) = self.frames.get(frame) else {
            return String::new();
        };
        let gate = shown
            .gate
            .map_or_else(|| "\u{2013}".to_owned(), |gate| gate.to_string());
        format!(
            "Detector {} · Energy window {} · Gate {gate} · Frame {} / {}",
            shown.detector,
            shown.energy_window,
            frame + 1,
            self.frames.len()
        )
    }
}

/// One of the three selectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NmSelector {
    /// The detector.
    Detector,
    /// The energy window.
    EnergyWindow,
    /// The gate.
    Gate,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2 detectors × 2 windows × 3 gates, gates fastest, as a gated image
    /// stores them.
    fn gated() -> NmFrames {
        let mut detectors = Vec::new();
        let mut windows = Vec::new();
        let mut gates = Vec::new();
        for detector in 1..=2 {
            for window in 1..=2 {
                for gate in 1..=3 {
                    detectors.push(detector);
                    windows.push(window);
                    gates.push(gate);
                }
            }
        }
        NmFrames::new(
            12,
            &[ENERGY_WINDOW_VECTOR, DETECTOR_VECTOR, TIME_SLOT_VECTOR],
            |tag| match tag {
                DETECTOR_VECTOR => Some(detectors.clone()),
                ENERGY_WINDOW_VECTOR => Some(windows.clone()),
                TIME_SLOT_VECTOR => Some(gates.clone()),
                _ => None,
            },
        )
    }

    #[test]
    fn the_selectors_offer_each_distinct_detector_window_and_gate() {
        let frames = gated();
        assert_eq!(frames.len(), 12);
        assert!(frames.gated());
        assert_eq!(frames.detectors(), [1, 2]);
        assert_eq!(frames.energy_windows(), [1, 2]);
        assert_eq!(frames.gates(), [1, 2, 3]);
    }

    #[test]
    fn each_choice_of_the_three_is_one_frame() {
        let frames = gated();
        assert_eq!(frames.frame_for(1, 1, Some(1)), Some(0));
        assert_eq!(frames.frame_for(1, 2, Some(3)), Some(5));
        assert_eq!(frames.frame_for(2, 2, Some(3)), Some(11));
        assert_eq!(frames.frame_for(3, 1, Some(1)), None);
        assert_eq!(frames.frame_for(1, 1, None), None);
        // Changing one selector keeps the other two.
        assert_eq!(frames.choose(5, NmSelector::Detector, 2), Some(11));
        assert_eq!(frames.choose(11, NmSelector::Gate, 1), Some(9));
        assert_eq!(frames.choose(9, NmSelector::EnergyWindow, 1), Some(6));
        assert_eq!(frames.choose(9, NmSelector::Gate, 7), None);
    }

    #[test]
    fn the_chip_names_detector_window_gate_and_frame() {
        let frames = gated();
        assert_eq!(
            frames.chip(5),
            "Detector 1 · Energy window 2 · Gate 3 · Frame 6 / 12"
        );
        assert_eq!(frames.chip(12), "");
    }

    #[test]
    fn an_ungated_image_has_no_gates_and_unnamed_vectors_count_as_1() {
        // The corpus's NM: two frames, two detectors, one window, and the
        // pointer names the energy window and detector vectors only.
        let frames = NmFrames::new(
            2,
            &[ENERGY_WINDOW_VECTOR, DETECTOR_VECTOR],
            |tag| match tag {
                ENERGY_WINDOW_VECTOR => Some(vec![1, 1]),
                DETECTOR_VECTOR => Some(vec![1, 2]),
                TIME_SLOT_VECTOR => Some(vec![1, 2]),
                _ => None,
            },
        );
        assert!(!frames.gated());
        assert!(frames.gates().is_empty());
        assert_eq!(frames.detectors(), [1, 2]);
        assert_eq!(frames.frame_for(2, 1, None), Some(1));
        assert_eq!(
            frames.chip(1),
            "Detector 2 · Energy window 1 · Gate \u{2013} · Frame 2 / 2"
        );
        // A vector shorter than the frames counts as absent.
        let short = NmFrames::new(3, &[DETECTOR_VECTOR], |_| Some(vec![1, 2]));
        assert_eq!(short.detectors(), [1]);
    }
}
