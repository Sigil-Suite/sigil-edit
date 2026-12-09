// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The filter panel of Find in all files (requirement 3.7).
//!
//! Four groups of checkboxes, each option with the count of matches it
//! covers, counted over every match whatever is ticked:
//!
//! - **Modality:** one per modality among the matches, in patient tree
//!   order.
//! - **Study:** one per study among the matches, in patient tree order,
//!   shown by its label. Studies are told apart by patient and Study
//!   Instance UID, so two studies with the same label are two options.
//! - **Value type (VR):** the [`VR_OPTIONS`] most frequent VRs among the
//!   matches, most frequent first, then [`OTHER_VRS`] for the rest, listed
//!   even when it covers none.
//! - **State:** [`ONLY_EDITED`], [`ONLY_PRIVATE`] and [`INSIDE_SEQUENCES`].
//!
//! At first every option is ticked, but the two *Only* boxes. A match shows
//! when its modality, its study and its VR are ticked, when it is edited if
//! *Only edited* is ticked, private if *Only private tags* is, and not in a
//! sequence if *Inside sequences* is unticked. Within a group the options
//! add up; across groups each narrows the others.
//!
//! What is unticked is kept by label, or for a study by the study, so the
//! filters stay as they are when the same search runs again over more files.

use std::collections::{BTreeSet, HashMap};
use std::hash::Hash;

use super::results::{FileFacts, FindResults};
use crate::tree::PatientKey;

/// A study as the *Study* group tells it apart: its patient and its Study
/// Instance UID.
type StudyId = (PatientKey, String);

/// The study `facts`' file is in.
fn study_id(facts: &FileFacts) -> StudyId {
    (facts.series.patient.clone(), facts.series.study_uid.clone())
}

/// How many VRs the panel lists by name.
pub const VR_OPTIONS: usize = 8;
/// The option for every VR not listed by name.
pub const OTHER_VRS: &str = "Other VRs";
/// The state option that shows only edited matches.
pub const ONLY_EDITED: &str = "Only edited";
/// The state option that shows only private matches.
pub const ONLY_PRIVATE: &str = "Only private tags";
/// The state option that, unticked, hides matches inside sequences.
pub const INSIDE_SEQUENCES: &str = "Inside sequences";

/// A group of the filter panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilterGroup {
    /// *MODALITY*.
    Modality,
    /// *STUDY*.
    Study,
    /// *VALUE TYPE (VR)*.
    Vr,
    /// *STATE*.
    State,
}

impl FilterGroup {
    /// The four groups, in the panel's order.
    pub const ALL: [FilterGroup; 4] = [
        FilterGroup::Modality,
        FilterGroup::Study,
        FilterGroup::Vr,
        FilterGroup::State,
    ];

    /// The group's heading.
    pub fn heading(self) -> &'static str {
        match self {
            FilterGroup::Modality => "MODALITY",
            FilterGroup::Study => "STUDY",
            FilterGroup::Vr => "VALUE TYPE (VR)",
            FilterGroup::State => "STATE",
        }
    }
}

/// One checkbox of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterOption {
    /// Its label.
    pub label: String,
    /// How many matches it covers.
    pub count: usize,
    /// Whether it is ticked.
    pub ticked: bool,
}

/// Every checkbox of the panel, by group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterOptions {
    /// *MODALITY*.
    pub modalities: Vec<FilterOption>,
    /// *STUDY*.
    pub studies: Vec<FilterOption>,
    /// *VALUE TYPE (VR)*, [`OTHER_VRS`] last.
    pub vrs: Vec<FilterOption>,
    /// *STATE*: [`ONLY_EDITED`], [`ONLY_PRIVATE`], [`INSIDE_SEQUENCES`].
    pub states: Vec<FilterOption>,
}

impl FilterOptions {
    /// The options of `group`.
    pub fn group(&self, group: FilterGroup) -> &[FilterOption] {
        match group {
            FilterGroup::Modality => &self.modalities,
            FilterGroup::Study => &self.studies,
            FilterGroup::Vr => &self.vrs,
            FilterGroup::State => &self.states,
        }
    }
}

/// What the filter panel has unticked, and its *Only* boxes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    hidden_modalities: BTreeSet<String>,
    hidden_studies: BTreeSet<StudyId>,
    hidden_vrs: BTreeSet<String>,
    hide_other_vrs: bool,
    only_edited: bool,
    only_private: bool,
    hide_in_sequences: bool,
}

/// The options of `results`' matches, told apart by the key `option`
/// gives with each one's label and order, each with its label and count,
/// in order.
fn tally<'a, K: Clone + Eq + Hash + Ord>(
    results: &'a FindResults,
    option: impl Fn(usize) -> Option<(K, &'a str, usize)>,
) -> Vec<(K, String, usize)> {
    let mut counts: HashMap<K, (usize, &str, usize)> = HashMap::new();
    for index in 0..results.matches.len() {
        if let Some((key, label, order)) = option(index) {
            let entry = counts.entry(key).or_insert((order, label, 0));
            entry.0 = entry.0.min(order);
            entry.2 += 1;
        }
    }
    let mut out: Vec<(usize, K, &str, usize)> = counts
        .into_iter()
        .map(|(key, (order, label, count))| (order, key, label, count))
        .collect();
    out.sort();
    out.into_iter()
        .map(|(_, key, label, count)| (key, label.to_owned(), count))
        .collect()
}

/// The modalities among `results`' matches, each with its count.
fn modalities(results: &FindResults) -> Vec<(String, String, usize)> {
    tally(results, |index| {
        results.facts_of(index).map(|facts| {
            (
                facts.modality.clone(),
                facts.modality.as_str(),
                facts.series_order,
            )
        })
    })
}

/// The studies among `results`' matches, each with its label and count.
fn studies(results: &FindResults) -> Vec<(StudyId, String, usize)> {
    tally(results, |index| {
        results
            .facts_of(index)
            .map(|facts| (study_id(facts), facts.study.as_str(), facts.series_order))
    })
}

/// The option of `key`, shown as `label`, covering `count` matches, ticked
/// unless `hidden` holds its key.
fn option<K: Ord>(hidden: &BTreeSet<K>, (key, label, count): (K, String, usize)) -> FilterOption {
    FilterOption {
        ticked: !hidden.contains(&key),
        label,
        count,
    }
}

/// The VRs listed by name: the most frequent first, then by name.
fn listed_vrs(results: &FindResults) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for m in &results.matches {
        *counts.entry(m.vr.as_str()).or_default() += 1;
    }
    let mut vrs: Vec<(String, usize)> = counts
        .into_iter()
        .map(|(vr, count)| (vr.to_owned(), count))
        .collect();
    vrs.sort_by(|(a, a_count), (b, b_count)| b_count.cmp(a_count).then_with(|| a.cmp(b)));
    vrs.truncate(VR_OPTIONS);
    vrs
}

impl Filters {
    /// Every option ticked, the *Only* boxes not.
    pub fn new() -> Self {
        Self::default()
    }

    /// *Clear filters*: back to [`Filters::new`].
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Whether nothing is filtered.
    pub fn is_clear(&self) -> bool {
        *self == Self::default()
    }

    /// The panel's options for `results`, with their counts and ticks.
    pub fn options(&self, results: &FindResults) -> FilterOptions {
        let listed = listed_vrs(results);
        let other = results.matches.len() - listed.iter().map(|(_, count)| count).sum::<usize>();
        let mut vrs: Vec<FilterOption> = listed
            .into_iter()
            .map(|(vr, count)| option(&self.hidden_vrs, (vr.clone(), vr, count)))
            .collect();
        vrs.push(FilterOption {
            label: OTHER_VRS.to_owned(),
            count: other,
            ticked: !self.hide_other_vrs,
        });
        let count = |test: fn(&super::results::Match) -> bool| {
            results.matches.iter().filter(|m| test(m)).count()
        };
        let states = vec![
            FilterOption {
                label: ONLY_EDITED.to_owned(),
                count: count(|m| m.edited),
                ticked: self.only_edited,
            },
            FilterOption {
                label: ONLY_PRIVATE.to_owned(),
                count: count(|m| m.private),
                ticked: self.only_private,
            },
            FilterOption {
                label: INSIDE_SEQUENCES.to_owned(),
                count: count(|m| m.in_sequence),
                ticked: !self.hide_in_sequences,
            },
        ];
        FilterOptions {
            modalities: modalities(results)
                .into_iter()
                .map(|o| option(&self.hidden_modalities, o))
                .collect(),
            studies: studies(results)
                .into_iter()
                .map(|o| option(&self.hidden_studies, o))
                .collect(),
            vrs,
            states,
        }
    }

    /// Ticks or unticks option `index` of `group`, as [`Filters::options`]
    /// lists them for `results`. An index out of range does nothing.
    pub fn toggle(&mut self, results: &FindResults, group: FilterGroup, index: usize) {
        let options = self.options(results);
        let Some(option) = options.group(group).get(index) else {
            return;
        };
        let flip = |set: &mut BTreeSet<String>| {
            if !set.remove(&option.label) {
                set.insert(option.label.clone());
            }
        };
        match group {
            FilterGroup::Modality => flip(&mut self.hidden_modalities),
            FilterGroup::Study => {
                if let Some((study, _, _)) = studies(results).into_iter().nth(index)
                    && !self.hidden_studies.remove(&study)
                {
                    self.hidden_studies.insert(study);
                }
            }
            FilterGroup::Vr if option.label == OTHER_VRS && index + 1 == options.vrs.len() => {
                self.hide_other_vrs = !self.hide_other_vrs;
            }
            FilterGroup::Vr => flip(&mut self.hidden_vrs),
            FilterGroup::State => match index {
                0 => self.only_edited = !self.only_edited,
                1 => self.only_private = !self.only_private,
                _ => self.hide_in_sequences = !self.hide_in_sequences,
            },
        }
    }

    /// The indexes of the matches of `results` that show, in order.
    pub fn visible(&self, results: &FindResults) -> Vec<usize> {
        let listed: BTreeSet<String> = listed_vrs(results).into_iter().map(|(vr, _)| vr).collect();
        results
            .matches
            .iter()
            .enumerate()
            .filter(|(index, m)| {
                let facts = results.facts_of(*index);
                let modality = facts.map_or("", |facts| facts.modality.as_str());
                let study_hidden =
                    facts.is_some_and(|facts| self.hidden_studies.contains(&study_id(facts)));
                let vr = if listed.contains(&m.vr) {
                    !self.hidden_vrs.contains(&m.vr)
                } else {
                    !self.hide_other_vrs
                };
                !self.hidden_modalities.contains(modality)
                    && !study_hidden
                    && vr
                    && (!self.only_edited || m.edited)
                    && (!self.only_private || m.private)
                    && (!self.hide_in_sequences || !m.in_sequence)
            })
            .map(|(index, _)| index)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::{EditSource, NoEdits};
    use crate::find::query::FindQuery;
    use crate::find::results::search;
    use crate::tags::NodePath;
    use crate::tree::build;
    use crate::tree::tests::{files_of, workspace_of};
    use crate::workspace::{FileId, Workspace};
    use test_corpus::CORPUS_PATIENT;

    fn workspace() -> Workspace {
        workspace_of(&[("p", &files_of(11, &CORPUS_PATIENT))])
    }

    fn results_with(workspace: &Workspace, text: &str, edits: &dyn EditSource) -> FindResults {
        let query = FindQuery {
            text: text.to_owned(),
            ..FindQuery::default()
        };
        search(workspace, &build(workspace), &query, edits).unwrap()
    }

    fn results(workspace: &Workspace, text: &str) -> FindResults {
        results_with(workspace, text, &NoEdits)
    }

    fn labels(options: &[FilterOption]) -> Vec<(&str, usize, bool)> {
        options
            .iter()
            .map(|o| (o.label.as_str(), o.count, o.ticked))
            .collect()
    }

    #[test]
    fn by_default_every_option_is_ticked_but_the_only_boxes() {
        let workspace = workspace();
        let results = results(&workspace, "SeriesInstanceUID");
        let filters = Filters::new();
        assert!(filters.is_clear());
        let options = filters.options(&results);
        assert_eq!(
            labels(&options.modalities),
            [
                ("CT", 7, true),
                // Its own, and the referenced CT series' inside a sequence.
                ("RTSTRUCT", 2, true),
                ("RTPLAN", 1, true),
                ("RTDOSE", 1, true),
            ]
        );
        assert_eq!(labels(&options.studies), [("SYN1 · 2026-01-01", 11, true)]);
        assert!(options.vrs.iter().all(|o| o.ticked));
        assert_eq!(options.vrs.last().unwrap().label, OTHER_VRS);
        assert_eq!(
            labels(&options.states),
            [
                (ONLY_EDITED, 0, false),
                (ONLY_PRIVATE, 0, false),
                (INSIDE_SEQUENCES, 1, true),
            ]
        );
        assert_eq!(filters.visible(&results).len(), results.matches.len());
    }

    #[test]
    fn options_add_up_within_a_group_and_narrow_across_groups() {
        let workspace = workspace();
        let results = results(&workspace, "SeriesInstanceUID");
        let mut filters = Filters::new();
        // Untick CT and RTSTRUCT: RTPLAN and RTDOSE remain.
        filters.toggle(&results, FilterGroup::Modality, 0);
        filters.toggle(&results, FilterGroup::Modality, 1);
        let visible = filters.visible(&results);
        let modalities: BTreeSet<&str> = visible
            .iter()
            .map(|&i| results.facts_of(i).unwrap().modality.as_str())
            .collect();
        assert_eq!(modalities, BTreeSet::from(["RTDOSE", "RTPLAN"]));
        // Counts are over every match, ticked or not.
        let options = filters.options(&results);
        assert_eq!(options.modalities[0].count, 7);
        assert!(!options.modalities[0].ticked);
        // Untick Inside sequences too: the RTSTRUCT's nested UID was
        // already hidden, and the two top-level ones stay.
        filters.toggle(&results, FilterGroup::State, 2);
        assert_eq!(filters.visible(&results).len(), 2);
        assert!(!filters.options(&results).states[2].ticked);
        // Tick CT again.
        filters.toggle(&results, FilterGroup::Modality, 0);
        assert_eq!(filters.visible(&results).len(), 2 + 7);
        filters.clear();
        assert!(filters.is_clear());
        assert_eq!(filters.visible(&results).len(), results.matches.len());
    }

    #[test]
    fn two_studies_with_the_same_label_are_two_options() {
        // The same patient's session from two seeds: two studies, each with
        // its own Study Instance UID, and the same date and description.
        let (first, second) = (files_of(11, &CORPUS_PATIENT), files_of(12, &CORPUS_PATIENT));
        let workspace = workspace_of(&[("a", &first), ("b", &second)]);
        let results = results(&workspace, "SeriesInstanceUID");
        let uids: BTreeSet<&str> = (0..results.matches.len())
            .map(|i| results.facts_of(i).unwrap().series.study_uid.as_str())
            .collect();
        assert_eq!(uids.len(), 2, "two studies");
        let mut filters = Filters::new();
        assert_eq!(
            labels(&filters.options(&results).studies),
            [
                ("SYN1 · 2026-01-01", 11, true),
                ("SYN1 · 2026-01-01", 11, true),
            ]
        );
        // Unticking one hides that study's matches only.
        filters.toggle(&results, FilterGroup::Study, 0);
        assert_eq!(
            labels(&filters.options(&results).studies),
            [
                ("SYN1 · 2026-01-01", 11, false),
                ("SYN1 · 2026-01-01", 11, true),
            ]
        );
        let visible = filters.visible(&results);
        assert_eq!(visible.len(), 11);
        let shown: BTreeSet<&str> = visible
            .iter()
            .map(|&i| results.facts_of(i).unwrap().series.study_uid.as_str())
            .collect();
        assert_eq!(shown.len(), 1);
        filters.toggle(&results, FilterGroup::Study, 0);
        assert_eq!(filters.visible(&results).len(), 22);
    }

    #[test]
    fn unticking_inside_sequences_hides_matches_in_sequences() {
        let workspace = workspace();
        let results = results(&workspace, "ReferencedSOPInstanceUID");
        assert!(results.matches.iter().all(|m| m.in_sequence));
        let mut filters = Filters::new();
        filters.toggle(&results, FilterGroup::State, 2);
        assert!(filters.visible(&results).is_empty());
    }

    struct EditedPlan(FileId);

    impl EditSource for EditedPlan {
        fn is_edited(&self, file: FileId, _path: &NodePath) -> bool {
            file == self.0
        }
    }

    #[test]
    fn only_edited_and_only_private_narrow_to_those_matches() {
        let workspace = workspace();
        let plan = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtplan-01.dcm")
            .unwrap()
            .id;
        let results = results_with(&workspace, "SeriesInstanceUID", &EditedPlan(plan));
        let mut filters = Filters::new();
        assert_eq!(filters.options(&results).states[0].count, 1);
        filters.toggle(&results, FilterGroup::State, 0);
        let visible = filters.visible(&results);
        assert_eq!(visible.len(), 1);
        assert_eq!(results.matches[visible[0]].file, plan);
        filters.toggle(&results, FilterGroup::State, 1);
        assert!(filters.visible(&results).is_empty(), "no private match");
    }

    #[test]
    fn vrs_past_the_eighth_fall_under_other_vrs() {
        let workspace = workspace();
        // Every element of every file.
        let results = results(&workspace, "0");
        let vrs: BTreeSet<&str> = results.matches.iter().map(|m| m.vr.as_str()).collect();
        assert!(vrs.len() > VR_OPTIONS, "{vrs:?}");
        let mut filters = Filters::new();
        let options = filters.options(&results);
        assert_eq!(options.vrs.len(), VR_OPTIONS + 1);
        // Most frequent first.
        assert!(
            options.vrs[..VR_OPTIONS]
                .windows(2)
                .all(|w| w[0].count >= w[1].count)
        );
        let listed: usize = options.vrs.iter().map(|o| o.count).sum();
        assert_eq!(listed, results.matches.len());
        let other = options.vrs[VR_OPTIONS].count;
        assert!(other > 0);
        filters.toggle(&results, FilterGroup::Vr, VR_OPTIONS);
        assert!(!filters.options(&results).vrs[VR_OPTIONS].ticked);
        assert_eq!(
            filters.visible(&results).len(),
            results.matches.len() - other
        );
        // Unticking a listed VR hides its matches only.
        let first = filters.options(&results).vrs[0].clone();
        filters.toggle(&results, FilterGroup::Vr, 0);
        assert_eq!(
            filters.visible(&results).len(),
            results.matches.len() - other - first.count
        );
    }

    #[test]
    fn other_vrs_is_listed_at_zero_and_a_bad_index_does_nothing() {
        let workspace = workspace();
        let results = results(&workspace, "PatientName");
        let mut filters = Filters::new();
        let options = filters.options(&results);
        assert_eq!(
            labels(&options.vrs),
            [("PN", 10, true), (OTHER_VRS, 0, true)]
        );
        filters.toggle(&results, FilterGroup::Modality, 99);
        assert!(filters.is_clear());
    }
}
