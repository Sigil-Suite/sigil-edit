// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The frame-of-reference check (requirement 11.15; Graphics page, Layers
//! panel and Status bar): whether the RT Structure Set, RT Dose and RT Plan
//! shown on an image series share its Frame of Reference, and what the
//! Layers panel and the status bar say.
//!
//! - [`ReferenceCheck::of`] checks each object shown against the series,
//!   each pair by [`frame_of_reference_matches`]: a UID missing or empty
//!   on either side shares none, so it is a mismatch.
//! - With no object shown there is nothing to check, and nothing is said.
//! - Each object is drawn only on a series that shares its frame
//!   ([`ReferenceCheck::draws`]): a mismatch hides that object's overlays
//!   and its section takes no clicks, while an object that matches is
//!   still drawn. Registrations are not shown (section 11), so a series
//!   with no matching object left to draw is shown as image only, its
//!   views dimmed.
//! - The texts are the page's: [`MATCH_TEXT`] and [`MATCH_STATUS`] when
//!   all match, [`MISMATCH_STATUS`] and [`ReferenceCheck::layers_text`]'s
//!   box when not. The page words the box for a CBCT and for all three
//!   objects; for another series, or fewer objects, it names the series
//!   *series* and only the objects that do not match.
//!
//! Nothing here changes a file.

use super::overlay::frame_of_reference_matches;

/// The Layers panel's line when every object shown shares the series'
/// Frame of Reference.
pub const MATCH_TEXT: &str = "Same frame of reference as plan, dose and structures";

/// The status bar's text when every object shown shares the series' Frame
/// of Reference.
pub const MATCH_STATUS: &str = "Frame of reference matches plan";

/// The status bar's text when an object shown does not.
pub const MISMATCH_STATUS: &str = "Different frame of reference from the plan";

/// The end of the mismatch box's text.
const REGISTRATION_NOTE: &str = "Registration display is part of Sigil RT.";

/// An RT object shown on a series, as the check names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Shown {
    /// The RT Structure Set: its structures.
    Structures,
    /// The RT Dose.
    Dose,
    /// The RT Plan: its beams.
    Plan,
}

impl Shown {
    /// What the mismatch box calls what it draws: *structures*, *dose* or
    /// *beams*.
    pub fn noun(self) -> &'static str {
        match self {
            Shown::Structures => "structures",
            Shown::Dose => "dose",
            Shown::Plan => "beams",
        }
    }
}

/// The result of the check: see the module's description.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReferenceCheck {
    /// No RT object is shown on the series: nothing to check.
    #[default]
    NoObjects,
    /// Every object shown shares the series' Frame of Reference.
    Match,
    /// These objects, in the order structures, dose, plan, do not.
    Mismatch(Vec<Shown>),
}

impl ReferenceCheck {
    /// Checks `objects`, each shown object with its Frame of Reference UID,
    /// against `series`, the series' own.
    pub fn of(series: Option<&str>, objects: &[(Shown, Option<&str>)]) -> Self {
        if objects.is_empty() {
            return ReferenceCheck::NoObjects;
        }
        let mut mismatched: Vec<Shown> = objects
            .iter()
            .filter(|(_, frame)| !frame_of_reference_matches(series, *frame))
            .map(|(shown, _)| *shown)
            .collect();
        mismatched.sort();
        mismatched.dedup();
        if mismatched.is_empty() {
            ReferenceCheck::Match
        } else {
            ReferenceCheck::Mismatch(mismatched)
        }
    }

    /// Whether an object shown does not share the series' frame.
    pub fn is_mismatch(&self) -> bool {
        matches!(self, ReferenceCheck::Mismatch(_))
    }

    /// Whether `shown`, when it is shown on the series, may be drawn on
    /// it: unless it is one of the objects that do not share its frame.
    /// An object that matches is drawn whatever the others do.
    pub fn draws(&self, shown: Shown) -> bool {
        match self {
            ReferenceCheck::Mismatch(objects) => !objects.contains(&shown),
            ReferenceCheck::NoObjects | ReferenceCheck::Match => true,
        }
    }

    /// The Layers panel's text under the series select: [`MATCH_TEXT`],
    /// the mismatch box's text, or nothing with no object. `cbct` names
    /// the series a CBCT, as the page does.
    pub fn layers_text(&self, cbct: bool) -> String {
        match self {
            ReferenceCheck::NoObjects => String::new(),
            ReferenceCheck::Match => MATCH_TEXT.to_owned(),
            ReferenceCheck::Mismatch(objects) => {
                let series = if cbct { "CBCT" } else { "series" };
                let nouns: Vec<&str> = objects.iter().map(|shown| shown.noun()).collect();
                let mut named = list(&nouns);
                if let Some(first) = named.get(..1).map(str::to_uppercase) {
                    named.replace_range(..1, &first);
                }
                format!(
                    "{named} can't be drawn on this {series}: it has its own frame of \
                     reference. {REGISTRATION_NOTE}"
                )
            }
        }
    }

    /// The status bar's frame-of-reference text: [`MATCH_STATUS`],
    /// [`MISMATCH_STATUS`], or nothing with no object.
    pub fn status_text(&self) -> &'static str {
        match self {
            ReferenceCheck::NoObjects => "",
            ReferenceCheck::Match => MATCH_STATUS,
            ReferenceCheck::Mismatch(_) => MISMATCH_STATUS,
        }
    }
}

/// `words` as a list: *a*, *a and b*, *a, b and c*.
fn list(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CT: Option<&str> = Some("1.2.3");
    const OTHER: Option<&str> = Some("1.2.4");

    #[test]
    fn every_object_on_the_series_frame_matches() {
        let check = ReferenceCheck::of(
            CT,
            &[
                (Shown::Structures, CT),
                (Shown::Dose, Some(" 1.2.3 ")),
                (Shown::Plan, CT),
            ],
        );
        assert_eq!(check, ReferenceCheck::Match);
        assert!(!check.is_mismatch());
        assert!(
            [Shown::Structures, Shown::Dose, Shown::Plan]
                .into_iter()
                .all(|shown| check.draws(shown))
        );
        assert_eq!(
            check.layers_text(false),
            "Same frame of reference as plan, dose and structures"
        );
        assert_eq!(check.status_text(), "Frame of reference matches plan");
    }

    #[test]
    fn each_object_on_another_frame_is_a_mismatch_named_in_the_box() {
        for (shown, named) in [
            (Shown::Structures, "Structures"),
            (Shown::Dose, "Dose"),
            (Shown::Plan, "Beams"),
        ] {
            let objects: Vec<(Shown, Option<&str>)> = [Shown::Structures, Shown::Dose, Shown::Plan]
                .into_iter()
                .map(|object| (object, if object == shown { OTHER } else { CT }))
                .collect();
            let check = ReferenceCheck::of(CT, &objects);
            assert_eq!(check, ReferenceCheck::Mismatch(vec![shown]));
            assert!(check.is_mismatch() && !check.draws(shown));
            // The objects that match are still drawn.
            for other in [Shown::Structures, Shown::Dose, Shown::Plan] {
                assert_eq!(check.draws(other), other != shown, "{other:?}");
            }
            assert_eq!(
                check.layers_text(false),
                format!(
                    "{named} can't be drawn on this series: it has its own frame of \
                     reference. Registration display is part of Sigil RT."
                )
            );
            assert_eq!(
                check.status_text(),
                "Different frame of reference from the plan"
            );
        }
    }

    #[test]
    fn several_on_another_frame_are_listed_in_order() {
        let check = ReferenceCheck::of(
            CT,
            &[
                (Shown::Plan, OTHER),
                (Shown::Structures, OTHER),
                (Shown::Dose, CT),
            ],
        );
        assert_eq!(
            check,
            ReferenceCheck::Mismatch(vec![Shown::Structures, Shown::Plan])
        );
        assert!(
            check
                .layers_text(false)
                .starts_with("Structures and beams can't be drawn on this series: ")
        );
    }

    #[test]
    fn a_cbct_of_its_own_frame_gets_the_pages_words() {
        let check = ReferenceCheck::of(
            Some("9.9"),
            &[
                (Shown::Structures, CT),
                (Shown::Dose, CT),
                (Shown::Plan, CT),
            ],
        );
        assert_eq!(
            check.layers_text(true),
            "Structures, dose and beams can't be drawn on this CBCT: it has its own \
             frame of reference. Registration display is part of Sigil RT."
        );
    }

    #[test]
    fn a_missing_uid_on_either_side_is_a_mismatch() {
        assert!(ReferenceCheck::of(None, &[(Shown::Structures, CT)]).is_mismatch());
        assert!(ReferenceCheck::of(CT, &[(Shown::Dose, None)]).is_mismatch());
        assert!(ReferenceCheck::of(Some(""), &[(Shown::Dose, Some(""))]).is_mismatch());
    }

    #[test]
    fn with_no_object_nothing_is_checked_or_said() {
        let check = ReferenceCheck::of(CT, &[]);
        assert_eq!(check, ReferenceCheck::NoObjects);
        assert!(check.draws(Shown::Structures) && check.draws(Shown::Dose));
        assert_eq!(check.layers_text(false), "");
        assert_eq!(check.status_text(), "");
        assert_eq!(ReferenceCheck::default(), ReferenceCheck::NoObjects);
    }
}
