// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Layers panel's Dose section as rules and state (requirements 11.8
//! and 11.23): the units a dose is in, % of a reference or Gy, the
//! isodose levels and their colours, and the texts that show them.
//!
//! - [`DoseUnits`]: Dose Units (3004,0002). RELATIVE has no Gy: its Gy
//!   side is disabled and every level and value shows in % (11.23,
//!   [`effective`]). Any other value is taken as Gy, DICOM's one other
//!   term.
//! - [`Reference`]: what 100% is. For a dose in Gy, the referenced plan's
//!   Target Prescription Dose (300A,0026), else the grid's largest dose;
//!   for RELATIVE, the value 1.0. [`to_percent`] and [`to_gy`] convert.
//! - [`Level`]: a level in % of the reference, its colour and whether it
//!   shows. The defaults are 105, 95, 80 and 50% shown and 20% hidden
//!   ([`default_levels`]), in fixed colours ([`level_colour`]).
//! - [`parse_levels`]: *Edit levels…*'s text, in the unit shown, into
//!   levels in %, highest first.
//! - [`level_label`], [`note_line`], [`scale_top_label`] and
//!   [`cursor_text`]: the texts that follow the % / Gy toggle.
//! - [`DoseOverlays`]: the section's state for the dose shown.
//!
//! Nothing here changes a file, and nothing is written anywhere.

use super::draw::ramp_colour;
use crate::FileId;
use crate::graphics::format_number;

/// Dose Units (3004,0002) as the graphics read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DoseUnits {
    /// Absolute dose, in Gy: `GY`, or any value but `RELATIVE`.
    #[default]
    Absolute,
    /// `RELATIVE`: a dose relative to some reference, with no Gy.
    Relative,
}

impl DoseUnits {
    /// The units Dose Units `text` gives: RELATIVE whatever its case and
    /// padding; anything else, or none, Gy.
    pub fn of(text: Option<&str>) -> DoseUnits {
        match text {
            Some(text) if text.trim().eq_ignore_ascii_case("RELATIVE") => DoseUnits::Relative,
            _ => DoseUnits::Absolute,
        }
    }

    /// Whether levels and values may show in Gy: never for RELATIVE
    /// (11.23).
    pub fn gy_allowed(self) -> bool {
        self == DoseUnits::Absolute
    }
}

/// The unit the % / Gy toggle chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Unit {
    /// % of the reference.
    #[default]
    Percent,
    /// Absolute dose, in Gy.
    Gy,
}

/// The unit levels and values show in: `chosen`, except that a RELATIVE
/// dose shows % only (11.23), and a dose with no reference to take a %
/// of shows Gy.
pub fn effective(chosen: Unit, units: DoseUnits, reference: Option<Reference>) -> Unit {
    if !units.gy_allowed() {
        Unit::Percent
    } else if reference.is_none() {
        Unit::Gy
    } else {
        chosen
    }
}

/// Where the reference dose, 100%, comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceSource {
    /// The referenced plan's Target Prescription Dose.
    Prescription,
    /// The grid's largest dose.
    Maximum,
    /// A RELATIVE dose's value 1.0.
    Relative,
}

/// What 100% is: a dose in the file's units, and where it comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reference {
    /// The dose that is 100%: Gy, or for RELATIVE the value 1.0.
    pub dose: f64,
    /// Where it comes from.
    pub source: ReferenceSource,
}

/// The reference dose of a dose in `units`, whose referenced plan
/// prescribes `prescription` Gy, if it does, and whose grid's largest dose
/// is `max`: for RELATIVE, 1.0; else the prescription when it is a
/// positive number, else the largest dose when it is above 0; else none.
pub fn reference_dose(units: DoseUnits, prescription: Option<f64>, max: f64) -> Option<Reference> {
    if units == DoseUnits::Relative {
        return Some(Reference {
            dose: 1.0,
            source: ReferenceSource::Relative,
        });
    }
    let positive = |value: f64| value.is_finite() && value > 0.0;
    if let Some(dose) = prescription.filter(|dose| positive(*dose)) {
        return Some(Reference {
            dose,
            source: ReferenceSource::Prescription,
        });
    }
    positive(max).then_some(Reference {
        dose: max,
        source: ReferenceSource::Maximum,
    })
}

/// `dose`, in the file's units, as % of `reference`.
pub fn to_percent(dose: f64, reference: f64) -> f64 {
    dose / reference * 100.0
}

/// `percent` of `reference`, in the file's units.
pub fn to_gy(percent: f64, reference: f64) -> f64 {
    percent / 100.0 * reference
}

/// One isodose level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// The level, in % of the reference.
    pub percent: f64,
    /// Its colour.
    pub colour: [u8; 3],
    /// Whether it shows.
    pub visible: bool,
}

/// The default levels with their colours, highest first: the board's.
const DEFAULTS: [(f64, [u8; 3], bool); 5] = [
    (105.0, [0xFF, 0xFF, 0xFF], true),
    (95.0, [0xF0, 0x44, 0x4F], true),
    (80.0, [0xF5, 0xA6, 0x23], true),
    (50.0, [0x42, 0x85, 0xF4], true),
    (20.0, [0xE5, 0x8F, 0xDB], false),
];

/// The colour of a level at `percent`: a default level's own colour, else
/// the wash's ramp at that level, of `top`%.
pub fn level_colour(percent: f64, top: f64) -> [u8; 3] {
    DEFAULTS
        .iter()
        .find(|(level, _, _)| (level - percent).abs() < 1e-9)
        .map_or_else(
            || ramp_colour(percent / top.max(f64::MIN_POSITIVE)),
            |(_, colour, _)| *colour,
        )
}

/// The levels a dose starts with: 105, 95, 80 and 50% shown, and 20%
/// hidden.
pub fn default_levels() -> Vec<Level> {
    DEFAULTS
        .iter()
        .map(|(percent, colour, visible)| Level {
            percent: *percent,
            colour: *colour,
            visible: *visible,
        })
        .collect()
}

/// The most levels *Edit levels…* takes.
pub const MAX_LEVELS: usize = 12;

/// *Edit levels…*'s text, levels in `unit` apart by commas, semicolons or
/// spaces, each perhaps followed by its unit (*95%*, *66.5 Gy*), as levels
/// in % of `reference`, highest first, each once. An error, as the dialog
/// shows it, for text that is not positive numbers, none or too many, Gy
/// for a RELATIVE dose (`gy_allowed` false), or a unit not shown.
pub fn parse_levels(
    text: &str,
    unit: Unit,
    reference: Option<Reference>,
    gy_allowed: bool,
) -> Result<Vec<f64>, String> {
    if unit == Unit::Gy && !gy_allowed {
        return Err("Dose Units RELATIVE: levels in % only".to_owned());
    }
    let mut percents = Vec::new();
    for word in text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|word| !word.is_empty())
    {
        let lower = word.to_ascii_lowercase();
        let (number, word_unit) = if let Some(number) = lower.strip_suffix('%') {
            (number, Some(Unit::Percent))
        } else if let Some(number) = lower.strip_suffix("gy") {
            (number, Some(Unit::Gy))
        } else {
            (lower.as_str(), None)
        };
        if word_unit.is_some_and(|given| given != unit) {
            return Err(match unit {
                Unit::Percent => format!("“{word}”: levels are in % here"),
                Unit::Gy => format!("“{word}”: levels are in Gy here"),
            });
        }
        if number.is_empty() {
            // A unit on its own, after its number (*95 %*).
            continue;
        }
        let value = number
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| format!("“{word}” is not a dose above 0"))?;
        let percent = match unit {
            Unit::Percent => value,
            Unit::Gy => {
                let reference = reference.ok_or("No reference dose to place Gy levels")?;
                to_percent(value, reference.dose)
            }
        };
        percents.push(percent);
    }
    if percents.is_empty() {
        return Err("Give at least one level".to_owned());
    }
    percents.sort_by(|a, b| b.total_cmp(a));
    percents.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    if percents.len() > MAX_LEVELS {
        return Err(format!("At most {MAX_LEVELS} levels"));
    }
    Ok(percents)
}

/// `percent` as a label: whole, or to one decimal where it has one.
fn percent_text(percent: f64) -> String {
    let text = format_number(percent, 1);
    let text = text.strip_suffix(".0").unwrap_or(&text).to_owned();
    format!("{text}%")
}

/// A level's label in `unit`: *105%*, or *73.50 Gy* of `reference`.
pub fn level_label(percent: f64, unit: Unit, reference: Option<Reference>) -> String {
    match (unit, reference) {
        (Unit::Gy, Some(reference)) => {
            format!("{} Gy", format_number(to_gy(percent, reference.dose), 2))
        }
        _ => percent_text(percent),
    }
}

/// The level each of `levels` is in `unit`, as *Edit levels…* starts its
/// text: *105, 95, 80* or *73.50, 66.50*.
pub fn levels_text(levels: &[Level], unit: Unit, reference: Option<Reference>) -> String {
    levels
        .iter()
        .map(|level| match (unit, reference) {
            (Unit::Gy, Some(reference)) => format_number(to_gy(level.percent, reference.dose), 2),
            _ => percent_text(level.percent).trim_end_matches('%').to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A dose, in the file's units, as `unit` shows it: *97.71%* or *68.41
/// Gy*, two decimals.
pub fn dose_text(dose: f64, unit: Unit, reference: Option<Reference>) -> String {
    match (unit, reference) {
        (Unit::Percent, Some(reference)) => {
            format!("{}%", format_number(to_percent(dose, reference.dose), 2))
        }
        _ => format!("{} Gy", format_number(dose, 2)),
    }
}

/// The Dose section's note line: what the levels are, then the dose at
/// the cursor when there is one. In %: *% of 70.00 Gy prescription · dose
/// at cursor 97.7%* (or *… Gy dose maximum*, or *% of relative dose 1.0*);
/// in Gy: *Absolute dose · dose at cursor 68.41 Gy*.
pub fn note_line(unit: Unit, reference: Option<Reference>, cursor: Option<f64>) -> String {
    let what = match (unit, reference) {
        (Unit::Percent, Some(reference)) => match reference.source {
            ReferenceSource::Prescription => {
                format!("% of {} Gy prescription", format_number(reference.dose, 2))
            }
            ReferenceSource::Maximum => {
                format!("% of {} Gy dose maximum", format_number(reference.dose, 2))
            }
            ReferenceSource::Relative => "% of relative dose 1.0".to_owned(),
        },
        _ => "Absolute dose".to_owned(),
    };
    match cursor {
        Some(dose) => {
            let at = match (unit, reference) {
                (Unit::Percent, Some(reference)) => {
                    format!("{}%", format_number(to_percent(dose, reference.dose), 1))
                }
                _ => format!("{} Gy", format_number(dose, 2)),
            };
            format!("{what} · dose at cursor {at}")
        }
        None => what,
    }
}

/// The scale bar's top label: the top of `levels`, the first, in `unit`;
/// empty with none.
pub fn scale_top_label(levels: &[Level], unit: Unit, reference: Option<Reference>) -> String {
    levels
        .first()
        .map(|level| level_label(level.percent, unit, reference))
        .unwrap_or_default()
}

/// The dose readout at the cursor, the nearest grid point's dose then the
/// trilinear one, in `unit`: *68.40 Gy · interp. 68.41 Gy*, or *97.71% ·
/// interp. 97.73%*.
pub fn cursor_text(
    nearest: f64,
    interpolated: f64,
    unit: Unit,
    reference: Option<Reference>,
) -> String {
    format!(
        "{} · interp. {}",
        dose_text(nearest, unit, reference),
        dose_text(interpolated, unit, reference)
    )
}

/// The Dose section's state for the dose shown on a series: see the
/// module's description.
///
/// - A dose first shown has isodose lines on, the wash off, the
///   default levels and the toggle on %. The choices are kept, in memory
///   only, while the same dose file is shown, across edits to it; another
///   dose starts afresh.
/// - A dose is drawn only on a series that shares its Frame of Reference
///   (`enabled`); otherwise nothing is drawn and the section takes no
///   clicks.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DoseOverlays {
    file: Option<FileId>,
    enabled: bool,
    units: DoseUnits,
    reference: Option<Reference>,
    chosen: Unit,
    isodose: bool,
    wash: bool,
    levels: Vec<Level>,
}

impl DoseOverlays {
    /// No dose shown.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows the dose `file` in `units`, with `reference` as 100%,
    /// `enabled` when it may be drawn on the series. The same file keeps
    /// the user's choices; another starts afresh.
    pub fn show(
        &mut self,
        file: FileId,
        units: DoseUnits,
        reference: Option<Reference>,
        enabled: bool,
    ) {
        if self.file != Some(file) {
            *self = DoseOverlays {
                file: Some(file),
                isodose: true,
                levels: default_levels(),
                ..Self::default()
            };
        }
        self.units = units;
        self.reference = reference;
        self.enabled = enabled;
    }

    /// Shows no dose; the next one shown starts afresh.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The dose file shown, if any.
    pub fn file(&self) -> Option<FileId> {
        self.file
    }

    /// Whether the dose may be drawn on the series: its Frame of
    /// Reference is the series'.
    pub fn enabled(&self) -> bool {
        self.file.is_some() && self.enabled
    }

    /// Dose Units of the dose shown.
    pub fn units(&self) -> DoseUnits {
        self.units
    }

    /// What 100% is, if anything.
    pub fn reference(&self) -> Option<Reference> {
        self.reference
    }

    /// Whether the toggle's Gy side takes clicks: not for RELATIVE (11.23).
    pub fn gy_allowed(&self) -> bool {
        self.units.gy_allowed()
    }

    /// Whether the toggle's % side takes clicks: only with a reference.
    pub fn percent_allowed(&self) -> bool {
        self.reference.is_some()
    }

    /// The unit levels and values show in ([`effective`]).
    pub fn unit(&self) -> Unit {
        effective(self.chosen, self.units, self.reference)
    }

    /// Whether isodose lines are on.
    pub fn isodose(&self) -> bool {
        self.isodose
    }

    /// Whether the colour wash is on.
    pub fn wash(&self) -> bool {
        self.wash
    }

    /// The levels, highest first.
    pub fn levels(&self) -> &[Level] {
        &self.levels
    }

    /// Whether dose is shown on the views: enabled, with isodose lines or
    /// the wash on. The scale bar and the RELATIVE chip show while it is.
    pub fn shown(&self) -> bool {
        self.enabled() && (self.isodose || self.wash)
    }

    /// The levels drawn as isodose lines: each shown level while isodose
    /// lines are on and the dose is enabled.
    pub fn drawn_lines(&self) -> Vec<Level> {
        if !self.enabled() || !self.isodose {
            return Vec::new();
        }
        self.levels.iter().filter(|l| l.visible).copied().collect()
    }

    /// Chooses `unit` on the toggle. Gives whether what shows changed:
    /// never for Gy on a RELATIVE dose, or while not enabled.
    pub fn set_unit(&mut self, unit: Unit) -> bool {
        if !self.enabled() || effective(unit, self.units, self.reference) != unit {
            return false;
        }
        let before = self.unit();
        self.chosen = unit;
        before != self.unit()
    }

    /// Turns isodose lines on or off. Gives whether it changed: never
    /// while not enabled.
    pub fn toggle_isodose(&mut self) -> bool {
        if !self.enabled() {
            return false;
        }
        self.isodose = !self.isodose;
        true
    }

    /// Turns the colour wash on or off. Gives whether it changed: never
    /// while not enabled.
    pub fn toggle_wash(&mut self) -> bool {
        if !self.enabled() {
            return false;
        }
        self.wash = !self.wash;
        true
    }

    /// Shows level `index` if hidden, else hides it. Gives whether it
    /// changed: never while not enabled.
    pub fn toggle_level(&mut self, index: usize) -> bool {
        let enabled = self.enabled();
        match self.levels.get_mut(index) {
            Some(level) if enabled => {
                level.visible = !level.visible;
                true
            }
            _ => false,
        }
    }

    /// Puts `percents`, highest first, in place of the levels, as *Edit
    /// levels…* gives them: a level already there keeps its checkbox, a
    /// new one shows. Gives whether they changed: never while not enabled.
    pub fn set_levels(&mut self, percents: &[f64]) -> bool {
        if !self.enabled() || percents.is_empty() {
            return false;
        }
        let top = percents[0];
        let levels: Vec<Level> = percents
            .iter()
            .map(|&percent| {
                self.levels
                    .iter()
                    .find(|level| (level.percent - percent).abs() < 1e-9)
                    .copied()
                    .unwrap_or(Level {
                        percent,
                        colour: level_colour(percent, top),
                        visible: true,
                    })
            })
            .collect();
        let changed = levels != self.levels;
        self.levels = levels;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESCRIPTION: Option<Reference> = Some(Reference {
        dose: 70.0,
        source: ReferenceSource::Prescription,
    });

    fn shown(units: DoseUnits, reference: Option<Reference>) -> DoseOverlays {
        let mut overlays = DoseOverlays::new();
        overlays.show(FileId(1), units, reference, true);
        overlays
    }

    #[test]
    fn dose_units_relative_is_read_whatever_its_case() {
        assert_eq!(DoseUnits::of(Some("GY")), DoseUnits::Absolute);
        assert_eq!(DoseUnits::of(Some(" relative ")), DoseUnits::Relative);
        assert_eq!(DoseUnits::of(None), DoseUnits::Absolute);
        assert!(DoseUnits::Absolute.gy_allowed());
        assert!(!DoseUnits::Relative.gy_allowed());
    }

    #[test]
    fn relative_dose_shows_percent_only() {
        let relative = reference_dose(DoseUnits::Relative, Some(70.0), 1.2);
        assert_eq!(
            relative,
            Some(Reference {
                dose: 1.0,
                source: ReferenceSource::Relative
            })
        );
        assert_eq!(
            effective(Unit::Gy, DoseUnits::Relative, relative),
            Unit::Percent
        );
        assert_eq!(
            effective(Unit::Gy, DoseUnits::Absolute, PRESCRIPTION),
            Unit::Gy
        );
        assert_eq!(
            effective(Unit::Percent, DoseUnits::Absolute, PRESCRIPTION),
            Unit::Percent
        );
        // No reference: Gy only.
        assert_eq!(
            effective(Unit::Percent, DoseUnits::Absolute, None),
            Unit::Gy
        );

        let mut overlays = shown(DoseUnits::Relative, relative);
        assert!(!overlays.gy_allowed());
        assert!(!overlays.set_unit(Unit::Gy), "the Gy side takes no click");
        assert_eq!(overlays.unit(), Unit::Percent);
        assert_eq!(
            parse_levels("60 Gy", Unit::Gy, relative, false),
            Err("Dose Units RELATIVE: levels in % only".to_owned())
        );
        assert_eq!(dose_text(0.977, overlays.unit(), relative), "97.70%");
        assert_eq!(
            note_line(overlays.unit(), relative, Some(0.977)),
            "% of relative dose 1.0 · dose at cursor 97.7%"
        );
    }

    #[test]
    fn the_reference_is_the_prescription_else_the_largest_dose() {
        assert_eq!(
            reference_dose(DoseUnits::Absolute, Some(70.0), 75.0),
            PRESCRIPTION
        );
        assert_eq!(
            reference_dose(DoseUnits::Absolute, None, 75.0),
            Some(Reference {
                dose: 75.0,
                source: ReferenceSource::Maximum
            })
        );
        assert_eq!(
            reference_dose(DoseUnits::Absolute, Some(0.0), 75.0).map(|r| r.source),
            Some(ReferenceSource::Maximum),
            "a prescription of 0 is none"
        );
        assert_eq!(reference_dose(DoseUnits::Absolute, None, 0.0), None);
    }

    #[test]
    fn percent_and_gy_convert_both_ways() {
        assert!((to_percent(68.39, 70.0) - 97.7).abs() < 1e-9);
        assert!((to_gy(105.0, 70.0) - 73.5).abs() < 1e-9);
        for percent in [0.0, 20.0, 97.7, 105.0, 250.0] {
            assert!((to_percent(to_gy(percent, 61.2), 61.2) - percent).abs() < 1e-9);
        }
    }

    #[test]
    fn the_default_levels_are_the_boards() {
        let levels = default_levels();
        let shown: Vec<(f64, bool)> = levels.iter().map(|l| (l.percent, l.visible)).collect();
        assert_eq!(
            shown,
            [
                (105.0, true),
                (95.0, true),
                (80.0, true),
                (50.0, true),
                (20.0, false)
            ]
        );
        assert_eq!(levels[0].colour, [255, 255, 255]);
        assert_eq!(level_colour(95.0, 105.0), levels[1].colour);
        // Another level takes the ramp's colour at its place.
        assert_eq!(level_colour(60.0, 120.0), ramp_colour(0.5));
    }

    #[test]
    fn labels_follow_the_toggle() {
        assert_eq!(level_label(105.0, Unit::Percent, PRESCRIPTION), "105%");
        assert_eq!(level_label(97.5, Unit::Percent, PRESCRIPTION), "97.5%");
        assert_eq!(level_label(105.0, Unit::Gy, PRESCRIPTION), "73.50 Gy");
        let levels = default_levels();
        assert_eq!(
            scale_top_label(&levels, Unit::Percent, PRESCRIPTION),
            "105%"
        );
        assert_eq!(scale_top_label(&levels, Unit::Gy, PRESCRIPTION), "73.50 Gy");
        assert_eq!(scale_top_label(&[], Unit::Gy, PRESCRIPTION), "");
        assert_eq!(
            levels_text(&levels[..2], Unit::Percent, PRESCRIPTION),
            "105, 95"
        );
        assert_eq!(
            levels_text(&levels[..2], Unit::Gy, PRESCRIPTION),
            "73.50, 66.50"
        );
    }

    #[test]
    fn the_note_line_and_cursor_follow_the_toggle() {
        assert_eq!(
            note_line(Unit::Percent, PRESCRIPTION, Some(68.39)),
            "% of 70.00 Gy prescription · dose at cursor 97.7%"
        );
        assert_eq!(
            note_line(Unit::Gy, PRESCRIPTION, Some(68.41)),
            "Absolute dose · dose at cursor 68.41 Gy"
        );
        assert_eq!(
            note_line(
                Unit::Percent,
                Some(Reference {
                    dose: 61.5,
                    source: ReferenceSource::Maximum
                }),
                None
            ),
            "% of 61.50 Gy dose maximum"
        );
        assert_eq!(note_line(Unit::Gy, PRESCRIPTION, None), "Absolute dose");
        assert_eq!(
            cursor_text(68.4, 68.41, Unit::Gy, PRESCRIPTION),
            "68.40 Gy · interp. 68.41 Gy"
        );
        assert_eq!(
            cursor_text(70.0, 35.0, Unit::Percent, PRESCRIPTION),
            "100.00% · interp. 50.00%"
        );
    }

    #[test]
    fn levels_are_parsed_in_the_unit_shown() {
        assert_eq!(
            parse_levels("95, 105 50;80", Unit::Percent, PRESCRIPTION, true),
            Ok(vec![105.0, 95.0, 80.0, 50.0])
        );
        assert_eq!(
            parse_levels("95% 95 30 %", Unit::Percent, PRESCRIPTION, true),
            Ok(vec![95.0, 30.0]),
            "each once, a unit after its number"
        );
        assert_eq!(
            parse_levels("35 Gy, 70gy", Unit::Gy, PRESCRIPTION, true),
            Ok(vec![100.0, 50.0])
        );
        assert!(parse_levels("", Unit::Percent, PRESCRIPTION, true).is_err());
        assert!(parse_levels("abc", Unit::Percent, PRESCRIPTION, true).is_err());
        assert!(parse_levels("-5", Unit::Percent, PRESCRIPTION, true).is_err());
        assert!(parse_levels("0", Unit::Percent, PRESCRIPTION, true).is_err());
        assert!(parse_levels("50 Gy", Unit::Percent, PRESCRIPTION, true).is_err());
        assert!(parse_levels("50%", Unit::Gy, PRESCRIPTION, true).is_err());
        let many = (1..=13)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse_levels(&many, Unit::Percent, PRESCRIPTION, true).is_err());
    }

    #[test]
    fn isodose_and_wash_are_separate_and_each_level_has_its_checkbox() {
        let mut overlays = shown(DoseUnits::Absolute, PRESCRIPTION);
        assert!(overlays.isodose() && !overlays.wash(), "lines on, wash off");
        assert!(overlays.shown());
        assert_eq!(overlays.unit(), Unit::Percent);
        assert_eq!(overlays.drawn_lines().len(), 4);
        assert!(overlays.toggle_wash());
        assert!(overlays.isodose() && overlays.wash(), "both on");
        assert!(overlays.toggle_isodose());
        assert!(!overlays.isodose() && overlays.wash(), "wash alone");
        assert!(overlays.drawn_lines().is_empty());
        assert!(overlays.shown());
        assert!(overlays.toggle_wash());
        assert!(!overlays.shown(), "neither: no dose shown");
        assert!(overlays.toggle_isodose());
        assert!(overlays.toggle_level(4));
        assert_eq!(overlays.drawn_lines().len(), 5);
        assert!(overlays.toggle_level(0));
        assert_eq!(overlays.drawn_lines()[0].percent, 95.0);
        assert!(!overlays.toggle_level(9));
        assert!(overlays.set_unit(Unit::Gy));
        assert_eq!(overlays.unit(), Unit::Gy);
        assert!(!overlays.set_unit(Unit::Gy), "already");
    }

    #[test]
    fn new_levels_keep_their_checkbox_and_another_dose_starts_afresh() {
        let mut overlays = shown(DoseUnits::Absolute, PRESCRIPTION);
        overlays.toggle_level(1); // 95% hidden.
        assert!(overlays.set_levels(&[100.0, 95.0, 60.0]));
        let levels = overlays.levels();
        assert_eq!(levels.len(), 3);
        assert!(levels[0].visible && !levels[1].visible && levels[2].visible);
        assert_eq!(levels[1].colour, default_levels()[1].colour);
        assert!(!overlays.set_levels(&[100.0, 95.0, 60.0]), "the same");
        overlays.toggle_wash();
        // The same file again, after an edit: kept.
        overlays.show(FileId(1), DoseUnits::Absolute, PRESCRIPTION, true);
        assert_eq!(overlays.levels().len(), 3);
        assert!(overlays.wash());
        // Another dose: afresh.
        overlays.show(FileId(2), DoseUnits::Absolute, PRESCRIPTION, true);
        assert_eq!(overlays.levels(), default_levels().as_slice());
        assert!(!overlays.wash());
        overlays.clear();
        assert_eq!(overlays.file(), None);
        assert!(!overlays.enabled() && !overlays.shown());
    }

    #[test]
    fn a_different_frame_of_reference_draws_nothing_and_takes_no_clicks() {
        let mut overlays = DoseOverlays::new();
        overlays.show(FileId(1), DoseUnits::Absolute, PRESCRIPTION, false);
        assert!(!overlays.enabled() && !overlays.shown());
        assert!(overlays.drawn_lines().is_empty());
        assert!(!overlays.toggle_isodose());
        assert!(!overlays.toggle_wash());
        assert!(!overlays.toggle_level(0));
        assert!(!overlays.set_unit(Unit::Gy));
        assert!(!overlays.set_levels(&[50.0]));
        assert!(overlays.isodose(), "its checkbox still shows it ticked");
    }
}
