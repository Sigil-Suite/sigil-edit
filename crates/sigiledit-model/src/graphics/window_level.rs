// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Window/level (requirement 11.1; the Feature's window/level decisions):
//! the presets, the default each series starts on, Auto, and changing it
//! by dragging.
//!
//! - Presets 1–5: Soft tissue 400/40, Lung 1500/−600, Bone 2000/400, Brain
//!   80/40, Abdomen 350/50; 0 is the file's own Window Center and Width.
//! - The default is the file's window when it has one; otherwise Soft
//!   tissue for CT, and Auto (the 1st to the 99th percentile of the
//!   displayed values) for MR, PET and NM ([`default_window`]).
//! - Dragging right widens, up raises the level, at a speed scaled to the
//!   current width; Ctrl slows it to a tenth. The width is never below 1
//!   ([`drag_window_level`]).
//! - The window is shared by every 2D view of a series
//!   ([`LinkedWindowLevel`]); zoom and pan are each view's own.

use super::series::Modality;
use super::short_number;

/// The narrowest window.
pub const MIN_WIDTH: f64 = 1.0;

/// How far a drag goes to change the width by the width itself.
pub const DRAG_PIXELS_PER_WIDTH: f64 = 200.0;

/// Ctrl's share of the drag speed.
pub const SLOW: f64 = 0.1;

/// A window: the values shown from black to white, in the displayed unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLevel {
    /// The value at mid-grey, the level.
    pub center: f64,
    /// The range from black to white; at least [`MIN_WIDTH`].
    pub width: f64,
}

impl WindowLevel {
    /// The window of `width` about `center`, its width at least
    /// [`MIN_WIDTH`].
    pub fn new(center: f64, width: f64) -> WindowLevel {
        WindowLevel {
            center,
            width: if width.is_nan() {
                MIN_WIDTH
            } else {
                width.max(MIN_WIDTH)
            },
        }
    }
}

/// A named window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// Its name, such as *Soft tissue*.
    pub name: &'static str,
    /// Its width.
    pub width: f64,
    /// Its level.
    pub level: f64,
}

impl Preset {
    /// Its window.
    pub fn window(&self) -> WindowLevel {
        WindowLevel::new(self.level, self.width)
    }
}

/// The CT presets, keys 1 to 5.
pub const PRESETS: [Preset; 5] = [
    Preset {
        name: "Soft tissue",
        width: 400.0,
        level: 40.0,
    },
    Preset {
        name: "Lung",
        width: 1500.0,
        level: -600.0,
    },
    Preset {
        name: "Bone",
        width: 2000.0,
        level: 400.0,
    },
    Preset {
        name: "Brain",
        width: 80.0,
        level: 40.0,
    },
    Preset {
        name: "Abdomen",
        width: 350.0,
        level: 50.0,
    },
];

/// The name of the choice that gives the file's own window, key 0.
pub const FROM_FILE: &str = "From file";

/// Where the window shown came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowChoice {
    /// The file's Window Center and Width.
    FromFile,
    /// One of [`PRESETS`], by index.
    Preset(usize),
    /// The 1st to the 99th percentile of the displayed values.
    Auto,
    /// Changed by hand since.
    Custom,
}

impl WindowChoice {
    /// Its name, as the toolbar shows it: *Soft tissue*, *From file*,
    /// *Auto* or *Custom*.
    pub fn name(self) -> &'static str {
        match self {
            WindowChoice::FromFile => FROM_FILE,
            WindowChoice::Preset(index) => PRESETS.get(index).map_or("Custom", |p| p.name),
            WindowChoice::Auto => "Auto",
            WindowChoice::Custom => "Custom",
        }
    }
}

/// The window a series starts on: the file's own when there is one, else
/// Soft tissue for CT, else Auto over `values`, the series' displayed
/// values.
pub fn default_window(
    modality: Modality,
    file: Option<WindowLevel>,
    values: &[f32],
) -> (WindowLevel, WindowChoice) {
    if let Some(window) = file {
        return (window, WindowChoice::FromFile);
    }
    if modality == Modality::Ct {
        return (PRESETS[0].window(), WindowChoice::Preset(0));
    }
    (auto_window(values), WindowChoice::Auto)
}

/// The value at the `fraction` percentile of `sorted`, nearest rank.
fn percentile(sorted: &[f32], fraction: f64) -> f64 {
    let last = sorted.len() - 1;
    let rank = (fraction * last as f64).round() as usize;
    f64::from(sorted[rank.min(last)])
}

/// Auto: the window from the 1st to the 99th percentile of `values`,
/// leaving out any that are not finite. A window of width 1 about 0 when
/// there are none.
pub fn auto_window(values: &[f32]) -> WindowLevel {
    let mut sorted: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return WindowLevel::new(0.0, MIN_WIDTH);
    }
    sorted.sort_by(f32::total_cmp);
    let low = percentile(&sorted, 0.01);
    let high = percentile(&sorted, 0.99);
    WindowLevel::new((low + high) / 2.0, high - low)
}

/// `window` after a drag of `dx`, `dy` screen pixels: right widens and up
/// (negative `dy`) raises the level, by the width every
/// [`DRAG_PIXELS_PER_WIDTH`] pixels, or a tenth of that when `slow`. The
/// width stays at least [`MIN_WIDTH`].
pub fn drag_window_level(window: WindowLevel, dx: f64, dy: f64, slow: bool) -> WindowLevel {
    let mut step = window.width / DRAG_PIXELS_PER_WIDTH;
    if slow {
        step *= SLOW;
    }
    WindowLevel::new(window.center - dy * step, window.width + dx * step)
}

/// The window/level readout: *W 400 L 40*.
pub fn label(window: WindowLevel) -> String {
    format!(
        "W {} L {}",
        short_number(window.width),
        short_number(window.center)
    )
}

/// The window/level a series' 2D views share, and where it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkedWindowLevel {
    /// The window shown.
    pub window: WindowLevel,
    /// Where it came from.
    pub choice: WindowChoice,
    /// The file's own, for key 0; `None` when the file has none.
    pub file: Option<WindowLevel>,
}

impl LinkedWindowLevel {
    /// Starts on [`default_window`].
    pub fn new(modality: Modality, file: Option<WindowLevel>, values: &[f32]) -> Self {
        let (window, choice) = default_window(modality, file, values);
        LinkedWindowLevel {
            window,
            choice,
            file,
        }
    }

    /// Changes it by a drag: see [`drag_window_level`].
    pub fn drag(&mut self, dx: f64, dy: f64, slow: bool) {
        self.window = drag_window_level(self.window, dx, dy, slow);
        self.choice = WindowChoice::Custom;
    }

    /// Chooses preset `index` of [`PRESETS`]; gives whether there is one.
    pub fn choose_preset(&mut self, index: usize) -> bool {
        let Some(preset) = PRESETS.get(index) else {
            return false;
        };
        self.window = preset.window();
        self.choice = WindowChoice::Preset(index);
        true
    }

    /// Chooses the file's own window; gives whether it has one.
    pub fn choose_from_file(&mut self) -> bool {
        let Some(window) = self.file else {
            return false;
        };
        self.window = window;
        self.choice = WindowChoice::FromFile;
        true
    }

    /// The readout: *W 400 L 40*.
    pub fn label(&self) -> String {
        label(self.window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presets_are_the_features() {
        let table: Vec<_> = PRESETS.iter().map(|p| (p.name, p.width, p.level)).collect();
        assert_eq!(
            table,
            [
                ("Soft tissue", 400.0, 40.0),
                ("Lung", 1500.0, -600.0),
                ("Bone", 2000.0, 400.0),
                ("Brain", 80.0, 40.0),
                ("Abdomen", 350.0, 50.0),
            ]
        );
        assert_eq!(WindowChoice::Preset(2).name(), "Bone");
        assert_eq!(WindowChoice::FromFile.name(), "From file");
    }

    #[test]
    fn the_default_is_the_files_else_soft_tissue_for_ct_else_auto() {
        let file = WindowLevel::new(50.0, 350.0);
        let values: Vec<f32> = (0..=100).map(|v| v as f32).collect();
        for modality in [Modality::Ct, Modality::Mr, Modality::Pet, Modality::Nm] {
            assert_eq!(
                default_window(modality, Some(file), &values),
                (file, WindowChoice::FromFile)
            );
        }
        assert_eq!(
            default_window(Modality::Ct, None, &values),
            (WindowLevel::new(40.0, 400.0), WindowChoice::Preset(0))
        );
        for modality in [Modality::Mr, Modality::Pet, Modality::Nm] {
            let (window, choice) = default_window(modality, None, &values);
            assert_eq!(choice, WindowChoice::Auto);
            assert_eq!(window, WindowLevel::new(50.0, 98.0), "1 to 99");
        }
    }

    #[test]
    fn auto_runs_from_the_1st_to_the_99th_percentile() {
        // 0..=1000, with outliers that Auto leaves out.
        let mut values: Vec<f32> = (0..=1000).map(|v| v as f32).collect();
        values.extend([f32::NAN, f32::INFINITY]);
        let window = auto_window(&values);
        assert_eq!(window, WindowLevel::new(500.0, 980.0));
        // One value, or none: width 1.
        assert_eq!(auto_window(&[7.0]), WindowLevel::new(7.0, 1.0));
        assert_eq!(auto_window(&[]), WindowLevel::new(0.0, 1.0));
    }

    #[test]
    fn dragging_right_widens_up_raises_the_level_and_ctrl_is_a_tenth() {
        let soft = WindowLevel::new(40.0, 400.0);
        // 200 px right doubles the width; 100 px up raises the level by
        // half the width.
        assert_eq!(
            drag_window_level(soft, 200.0, 0.0, false),
            WindowLevel::new(40.0, 800.0)
        );
        assert_eq!(
            drag_window_level(soft, 0.0, -100.0, false),
            WindowLevel::new(240.0, 400.0)
        );
        // The speed scales with the width: the same drag on a narrow
        // window moves less.
        let brain = WindowLevel::new(40.0, 80.0);
        assert_eq!(
            drag_window_level(brain, 20.0, 0.0, false),
            WindowLevel::new(40.0, 88.0)
        );
        // Ctrl: a tenth.
        assert_eq!(
            drag_window_level(soft, 200.0, 100.0, true),
            WindowLevel::new(20.0, 440.0)
        );
    }

    #[test]
    fn the_width_never_goes_below_1() {
        let soft = WindowLevel::new(40.0, 400.0);
        let narrowed = drag_window_level(soft, -10_000.0, 0.0, false);
        assert_eq!(narrowed.width, 1.0);
        assert_eq!(WindowLevel::new(0.0, -5.0).width, 1.0);
        assert_eq!(WindowLevel::new(0.0, f64::NAN).width, 1.0);
        // From width 1, a drag right widens again.
        assert!(drag_window_level(narrowed, 200.0, 0.0, false).width > 1.0);
    }

    #[test]
    fn the_readout_says_width_then_level() {
        assert_eq!(label(WindowLevel::new(40.0, 400.0)), "W 400 L 40");
        assert_eq!(
            label(WindowLevel::new(-600.0, 1500.0)),
            "W 1500 L \u{2212}600"
        );
        assert_eq!(label(WindowLevel::new(3.1, 6.2)), "W 6.2 L 3.1");
    }

    #[test]
    fn presets_and_the_files_window_are_chosen_by_hand() {
        let mut linked = LinkedWindowLevel::new(Modality::Ct, None, &[]);
        assert_eq!(linked.label(), "W 400 L 40");
        assert!(linked.choose_preset(2));
        assert_eq!(linked.window, WindowLevel::new(400.0, 2000.0));
        assert_eq!(linked.choice, WindowChoice::Preset(2));
        assert!(!linked.choose_preset(5));
        assert!(!linked.choose_from_file(), "the file has none");
        linked.drag(10.0, 0.0, false);
        assert_eq!(linked.choice, WindowChoice::Custom);
        let mut with_file =
            LinkedWindowLevel::new(Modality::Mr, Some(WindowLevel::new(300.0, 600.0)), &[]);
        with_file.choose_preset(0);
        assert!(with_file.choose_from_file());
        assert_eq!(with_file.window, WindowLevel::new(300.0, 600.0));
    }
}
