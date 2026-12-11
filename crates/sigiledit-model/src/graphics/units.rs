// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The units the viewports show values in (requirements 1.19, 11.24).
//!
//! - [`rescale`]: stored values through Rescale Slope and Intercept: CT in
//!   Hounsfield units, MR (classic and enhanced) and NM in their stored
//!   values, PET in its Units (0054,1001), such as Bq/ml.
//! - [`suv_bw`]: PET in SUVbw when every tag it needs is there:
//!
//!   `SUVbw = value [Bq/ml] × weight [g] / (dose [Bq] × 2^(−Δt / half-life))`
//!
//!   where the dose is the Radionuclide Total Dose, decayed from the
//!   Radiopharmaceutical Start Time to the time the images are decay
//!   corrected to: with Decay Correction START, the Series Time, or the
//!   earliest Acquisition Time when that is earlier; with ADMIN, the start
//!   time itself (Δt = 0). Δt that comes out negative is taken across
//!   midnight.
//!
//!   The tags it needs: Radionuclide Total Dose (0018,1074), Radionuclide
//!   Half Life (0018,1075) and Radiopharmaceutical Start Time (0018,1072),
//!   in the Radiopharmaceutical Information Sequence (0054,0016); Patient's
//!   Weight (0010,1030), Acquisition Time (0008,0032), Series Time
//!   (0008,0031) and Decay Correction (0054,1102). When any is missing, the
//!   series shows in its stored units, with a note naming every one
//!   ([`SuvError::note`]). Decay Correction NONE, or Units other than
//!   BQML, give stored units too, with a note saying so.

use crate::pixels::Frame;

/// Every stored value of `frame` through `slope` and `intercept`, one per
/// pixel: `value × slope + intercept`. A colour frame gives the mean of
/// each pixel's samples.
pub fn rescale(frame: &Frame, slope: f64, intercept: f64) -> Vec<f32> {
    let spp = usize::from(frame.samples_per_pixel.max(1));
    let pixels = frame.values.len() / spp;
    (0..pixels)
        .map(|pixel| {
            let sum: i64 = (0..spp)
                .filter_map(|sample| frame.values.get(pixel * spp + sample))
                .sum();
            let stored = sum as f64 / spp as f64;
            (stored * slope + intercept) as f32
        })
        .collect()
}

/// The unit a PET series' Units (0054,1001) names, as the title shows it:
/// *Bq/ml* for `BQML`, *counts* for `CNTS`, otherwise the term itself.
pub fn pet_unit(units: Option<&str>) -> String {
    match units.map(str::trim) {
        Some("BQML") => "Bq/ml".to_owned(),
        Some("CNTS") => "counts".to_owned(),
        Some("") | None => String::new(),
        Some(other) => other.to_owned(),
    }
}

/// A tag SUVbw needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SuvTag {
    /// Radionuclide Total Dose (0018,1074).
    TotalDose,
    /// Radionuclide Half Life (0018,1075).
    HalfLife,
    /// Radiopharmaceutical Start Time (0018,1072).
    StartTime,
    /// Patient's Weight (0010,1030).
    Weight,
    /// Acquisition Time (0008,0032).
    AcquisitionTime,
    /// Series Time (0008,0031).
    SeriesTime,
    /// Decay Correction (0054,1102).
    DecayCorrection,
}

impl SuvTag {
    /// Every one, in the order notes name them.
    pub const ALL: [SuvTag; 7] = [
        SuvTag::TotalDose,
        SuvTag::HalfLife,
        SuvTag::StartTime,
        SuvTag::Weight,
        SuvTag::AcquisitionTime,
        SuvTag::SeriesTime,
        SuvTag::DecayCorrection,
    ];

    /// Its attribute name, as notes name it.
    pub fn name(self) -> &'static str {
        match self {
            SuvTag::TotalDose => "Radionuclide Total Dose",
            SuvTag::HalfLife => "Radionuclide Half Life",
            SuvTag::StartTime => "Radiopharmaceutical Start Time",
            SuvTag::Weight => "Patient's Weight",
            SuvTag::AcquisitionTime => "Acquisition Time",
            SuvTag::SeriesTime => "Series Time",
            SuvTag::DecayCorrection => "Decay Correction",
        }
    }
}

/// What SUVbw is worked out from, as a PET series' headers give it; `None`
/// where a tag is absent, empty or not a number or time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SuvInputs {
    /// Radionuclide Total Dose, in Bq.
    pub total_dose: Option<f64>,
    /// Radionuclide Half Life, in seconds.
    pub half_life: Option<f64>,
    /// Radiopharmaceutical Start Time, in seconds after midnight.
    pub start_time: Option<f64>,
    /// Patient's Weight, in kg.
    pub weight: Option<f64>,
    /// The earliest Acquisition Time of the series, in seconds after
    /// midnight.
    pub acquisition_time: Option<f64>,
    /// Series Time, in seconds after midnight.
    pub series_time: Option<f64>,
    /// Decay Correction, such as `START`.
    pub decay_correction: Option<String>,
    /// Units (0054,1001), such as `BQML`.
    pub units: Option<String>,
}

/// SUVbw from stored values: `SUVbw = value × factor`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SuvScale {
    /// Grams per becquerel of decayed dose.
    pub factor: f64,
}

/// Why a PET series cannot be shown in SUVbw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuvError {
    /// These tags are missing, every one, in [`SuvTag::ALL`]'s order.
    Missing(Vec<SuvTag>),
    /// The tags are there but say SUV cannot be worked out: why.
    Unusable(String),
}

impl SuvError {
    /// The warning note: *No SUV: Radiopharmaceutical Start Time and
    /// Patient's Weight missing*, naming every missing tag.
    pub fn note(&self) -> String {
        match self {
            SuvError::Missing(tags) => {
                let names: Vec<&str> = tags.iter().map(|tag| tag.name()).collect();
                format!("No SUV: {} missing", join_names(&names))
            }
            SuvError::Unusable(why) => format!("No SUV: {why}"),
        }
    }
}

/// `names` as a list: *A*, *A and B*, *A, B and C*.
fn join_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Seconds in a day, for times across midnight.
const DAY: f64 = 86_400.0;

/// SUVbw's scale for a series with `inputs`, or why there is none: see the
/// module's description.
pub fn suv_bw(inputs: &SuvInputs) -> Result<SuvScale, SuvError> {
    let missing: Vec<SuvTag> = SuvTag::ALL
        .into_iter()
        .filter(|tag| match tag {
            SuvTag::TotalDose => inputs.total_dose.is_none(),
            SuvTag::HalfLife => inputs.half_life.is_none(),
            SuvTag::StartTime => inputs.start_time.is_none(),
            SuvTag::Weight => inputs.weight.is_none(),
            SuvTag::AcquisitionTime => inputs.acquisition_time.is_none(),
            SuvTag::SeriesTime => inputs.series_time.is_none(),
            SuvTag::DecayCorrection => inputs
                .decay_correction
                .as_deref()
                .is_none_or(|text| text.trim().is_empty()),
        })
        .collect();
    if !missing.is_empty() {
        return Err(SuvError::Missing(missing));
    }
    let (
        Some(dose),
        Some(half_life),
        Some(start),
        Some(weight),
        Some(acquisition),
        Some(series),
        Some(decay),
    ) = (
        inputs.total_dose,
        inputs.half_life,
        inputs.start_time,
        inputs.weight,
        inputs.acquisition_time,
        inputs.series_time,
        inputs.decay_correction.as_deref().map(str::trim),
    )
    else {
        return Err(SuvError::Missing(missing));
    };
    if let Some(units) = inputs.units.as_deref().map(str::trim)
        && units != "BQML"
    {
        return Err(SuvError::Unusable(format!("Units is {units}, not BQML")));
    }
    for (value, tag) in [
        (dose, SuvTag::TotalDose),
        (half_life, SuvTag::HalfLife),
        (weight, SuvTag::Weight),
    ] {
        if value <= 0.0 {
            return Err(SuvError::Unusable(format!("{} is not above 0", tag.name())));
        }
    }
    let elapsed = match decay {
        "START" => {
            let scan = series.min(acquisition);
            (scan - start).rem_euclid(DAY)
        }
        "ADMIN" => 0.0,
        other => {
            return Err(SuvError::Unusable(format!("Decay Correction is {other}")));
        }
    };
    let decayed = dose * 2f64.powf(-elapsed / half_life);
    Ok(SuvScale {
        factor: weight * 1000.0 / decayed,
    })
}

/// A Time (TM) value in seconds after midnight: `HHMMSS.FFFFFF`, any part
/// after the hours optional, or the old `HH:MM:SS` form. `None` when it is
/// not one.
pub fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim();
    let compact: String = text.chars().filter(|&c| c != ':').collect();
    let (whole, fraction) = match compact.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (compact.as_str(), ""),
    };
    if whole.len() < 2 || whole.len() % 2 == 1 || whole.len() > 6 {
        return None;
    }
    if !whole.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |at: usize| -> f64 {
        whole
            .get(at..at + 2)
            .and_then(|digits| digits.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let (hours, minutes, seconds) = (part(0), part(2), part(4));
    if hours >= 24.0 || minutes >= 60.0 || seconds >= 61.0 {
        return None;
    }
    let fraction = if fraction.is_empty() {
        0.0
    } else {
        format!("0.{fraction}").parse::<f64>().ok()?
    };
    Some(hours * 3600.0 + minutes * 60.0 + seconds + fraction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::FrameValues;

    /// A series whose dose decays by half: 140 MBq, a half life of 6600 s,
    /// injected 6600 s before the series, 70 kg, so the factor is 70,000 g
    /// / 70 MBq = 0.001.
    fn complete() -> SuvInputs {
        SuvInputs {
            total_dose: Some(140e6),
            half_life: Some(6600.0),
            start_time: Some(parse_time("101000").unwrap()),
            weight: Some(70.0),
            acquisition_time: Some(parse_time("120000").unwrap()),
            series_time: Some(parse_time("120000").unwrap()),
            decay_correction: Some("START".into()),
            units: Some("BQML".into()),
        }
    }

    #[test]
    fn rescale_gives_hounsfield_units_and_stored_values() {
        let frame = Frame {
            rows: 1,
            columns: 3,
            samples_per_pixel: 1,
            photometric: "MONOCHROME2".into(),
            values: FrameValues::U16(vec![0, 1024, 1064]),
        };
        assert_eq!(rescale(&frame, 1.0, -1024.0), [-1024.0, 0.0, 40.0]);
        assert_eq!(rescale(&frame, 0.5, 0.0), [0.0, 512.0, 532.0]);
        let signed = Frame {
            values: FrameValues::I16(vec![-1000, 0, 40]),
            ..frame.clone()
        };
        assert_eq!(rescale(&signed, 1.0, 0.0), [-1000.0, 0.0, 40.0]);
        let colour = Frame {
            columns: 1,
            samples_per_pixel: 3,
            values: FrameValues::U16(vec![0, 3, 6]),
            ..frame
        };
        assert_eq!(rescale(&colour, 1.0, 0.0), [3.0]);
    }

    #[test]
    fn suv_matches_hand_computed_values() {
        // ADMIN: no decay. 70 kg, 350 MBq: 70,000 / 350e6 = 0.0002 g/Bq,
        // so 5,000 Bq/ml is SUV 1.0.
        let admin = SuvInputs {
            total_dose: Some(350e6),
            decay_correction: Some("ADMIN".into()),
            ..complete()
        };
        let scale = suv_bw(&admin).unwrap();
        assert!((scale.factor - 0.0002).abs() < 1e-12);
        assert!((5_000.0 * scale.factor - 1.0).abs() < 1e-9);
    }

    #[test]
    fn suv_decays_the_dose_to_the_scan() {
        // START, one half-life after injection: 140 MBq decays to 70 MBq,
        // so 70,000 g / 70e6 Bq = 0.001; 7,400 Bq/ml is SUV 7.4.
        let scale = suv_bw(&complete()).unwrap();
        assert!((scale.factor - 0.001).abs() < 1e-12, "{scale:?}");
        assert!((7_400.0 * scale.factor - 7.4).abs() < 1e-9);
        // An earlier Acquisition Time decays to it instead: half a
        // half-life (3300 s) after injection, 140e6 / √2 Bq.
        let earlier = SuvInputs {
            acquisition_time: Some(parse_time("110500").unwrap()),
            ..complete()
        };
        let factor = suv_bw(&earlier).unwrap().factor;
        let expected = 70_000.0 / (140e6 / 2f64.sqrt());
        assert!((factor - expected).abs() < 1e-12, "{factor} {expected}");
        // Injected before midnight, scanned after.
        let midnight = SuvInputs {
            start_time: Some(parse_time("231000").unwrap()),
            acquisition_time: Some(parse_time("010000").unwrap()),
            series_time: Some(parse_time("010000").unwrap()),
            ..complete()
        };
        assert!((suv_bw(&midnight).unwrap().factor - 0.001).abs() < 1e-12);
    }

    // @req-11.24: the note names every missing tag, not only the first.
    #[test]
    fn the_note_names_every_missing_tag() {
        let lacking = SuvInputs {
            start_time: None,
            weight: None,
            decay_correction: Some("  ".into()),
            ..complete()
        };
        let error = suv_bw(&lacking).unwrap_err();
        assert_eq!(
            error,
            SuvError::Missing(vec![
                SuvTag::StartTime,
                SuvTag::Weight,
                SuvTag::DecayCorrection
            ])
        );
        assert_eq!(
            error.note(),
            "No SUV: Radiopharmaceutical Start Time, Patient's Weight and Decay Correction missing"
        );
        let two = SuvInputs {
            start_time: None,
            weight: None,
            ..complete()
        };
        assert_eq!(
            suv_bw(&two).unwrap_err().note(),
            "No SUV: Radiopharmaceutical Start Time and Patient's Weight missing"
        );
        let none = SuvInputs::default();
        let SuvError::Missing(all) = suv_bw(&none).unwrap_err() else {
            panic!("missing");
        };
        assert_eq!(all, SuvTag::ALL);
        assert_eq!(
            SuvError::Missing(vec![SuvTag::SeriesTime]).note(),
            "No SUV: Series Time missing"
        );
    }

    #[test]
    fn tags_that_say_suv_cannot_be_worked_out_give_a_note() {
        let none = SuvInputs {
            decay_correction: Some("NONE".into()),
            ..complete()
        };
        assert_eq!(
            suv_bw(&none).unwrap_err().note(),
            "No SUV: Decay Correction is NONE"
        );
        let counts = SuvInputs {
            units: Some("CNTS".into()),
            ..complete()
        };
        assert_eq!(
            suv_bw(&counts).unwrap_err().note(),
            "No SUV: Units is CNTS, not BQML"
        );
        let zero = SuvInputs {
            weight: Some(0.0),
            ..complete()
        };
        assert_eq!(
            suv_bw(&zero).unwrap_err().note(),
            "No SUV: Patient's Weight is not above 0"
        );
    }

    #[test]
    fn times_are_read_in_both_forms() {
        assert_eq!(parse_time("120000"), Some(43_200.0));
        assert_eq!(parse_time("101000.5"), Some(36_600.5));
        assert_eq!(parse_time("10"), Some(36_000.0));
        assert_eq!(parse_time("1030"), Some(37_800.0));
        assert_eq!(parse_time("10:30:00"), Some(37_800.0));
        for bad in ["", "1", "12345", "2500", "12a000", "126000"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn pet_units_are_named_as_the_title_shows_them() {
        assert_eq!(pet_unit(Some("BQML")), "Bq/ml");
        assert_eq!(pet_unit(Some("CNTS")), "counts");
        assert_eq!(pet_unit(Some("GML")), "GML");
        assert_eq!(pet_unit(None), "");
    }
}
