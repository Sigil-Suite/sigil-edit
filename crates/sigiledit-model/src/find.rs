// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Find in all files (requirement 3.7): search every open file by tag
//! number, keyword or value, then group, filter and export the matches.
//!
//! - [`query`]: the [`FindQuery`], its *Match in* pills and match options,
//!   and the [`Matcher`] a row matches it by.
//! - [`results`]: [`search`], every open file searched, and the
//!   [`FindResults`].
//! - [`filters`]: the filter panel, [`Filters`], with each option's count.
//! - [`export`]: *Export CSV*.
//! - Here: grouping the matches that show by value, series or file
//!   ([`groups`]), the summary row ([`summary`]) and the status bar's texts
//!   ([`status_text`], [`pending_text`]).
//!
//! Searching, grouping and filtering read the workspace and change nothing:
//! no file, and no pending change.

pub mod export;
pub mod filters;
pub mod query;
pub mod results;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub use filters::{FilterGroup, FilterOption, FilterOptions, Filters};
pub use query::{FindError, FindQuery, Matcher};
pub use results::{FileFacts, FindResults, Match, search};

use crate::tags::value::EMPTY;
use crate::text::group_thousands;
use crate::tree::labels::count_text;
use crate::workspace::FileId;

/// How the results are grouped: one is always chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GroupBy {
    /// By the value shown, the default.
    #[default]
    Value,
    /// By series.
    Series,
    /// By file.
    File,
}

/// What is added to the series text of a row with a pending edit.
pub const PENDING: &str = " · pending";

/// A row beneath a group: one file, or under [`GroupBy::File`] one match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    /// The *VALUE* column: the file name, or `(gggg,eeee) Keyword = value`.
    pub label: String,
    /// The *SERIES* column: the file's place in its series, such as
    /// *instance 1 of 88*; empty for a match.
    pub detail: String,
    /// The file.
    pub file: FileId,
    /// The matches the row stands for, indexes into the results.
    pub members: Vec<usize>,
    /// Whether one of them has a pending edit.
    pub pending: bool,
}

/// One group row and the rows beneath it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The *VALUE* column: the value, *(empty)*, or for a series group its
    /// one value or how many there are; the file name for a file group.
    pub label: String,
    /// How many files have a match in the group.
    pub files: usize,
    /// The *MODALITY* column: the modalities, joined with `, `.
    pub modality: String,
    /// The *SERIES* column: the one series' study and series, or *N
    /// series*, then [`PENDING`] when a match has a pending edit.
    pub series: String,
    /// The matches in the group, indexes into the results, in order.
    pub members: Vec<usize>,
    /// The rows beneath it.
    pub children: Vec<Child>,
    /// Whether one of its matches has a pending edit.
    pub pending: bool,
}

/// The value a match is grouped and shown by: *(empty)* for no text.
fn shown_value(m: &Match) -> &str {
    if m.value.is_empty() { EMPTY } else { &m.value }
}

/// The matches at `visible` grouped `by`. Value groups come most files
/// first, then by value; series and file groups in patient tree order.
pub fn groups(results: &FindResults, visible: &[usize], by: GroupBy) -> Vec<Group> {
    // Each group's sort key and members.
    let mut keyed: BTreeMap<(usize, String), Vec<usize>> = BTreeMap::new();
    for &index in visible {
        let Some(m) = results.matches.get(index) else {
            continue;
        };
        let facts = results.facts(m.file);
        let key = match by {
            GroupBy::Value => (0, shown_value(m).to_owned()),
            GroupBy::Series => (facts.map_or(usize::MAX, |f| f.series_order), String::new()),
            GroupBy::File => (facts.map_or(usize::MAX, |f| f.order), String::new()),
        };
        keyed.entry(key).or_default().push(index);
    }
    let mut groups: Vec<Group> = keyed
        .into_iter()
        .map(|((_, value), members)| group(results, by, value, members))
        .collect();
    if by == GroupBy::Value {
        groups.sort_by(|a, b| b.files.cmp(&a.files).then_with(|| a.label.cmp(&b.label)));
    }
    groups
}

/// One group of `members`; `value` is its value under [`GroupBy::Value`].
fn group(results: &FindResults, by: GroupBy, value: String, members: Vec<usize>) -> Group {
    let matches = || members.iter().filter_map(|&i| results.matches.get(i));
    let pending = matches().any(|m| m.edited);
    // The files, in patient tree order, each with its members.
    let mut files: BTreeMap<(usize, FileId), Vec<usize>> = BTreeMap::new();
    for &index in &members {
        let m = &results.matches[index];
        let order = results.facts(m.file).map_or(usize::MAX, |f| f.order);
        files.entry((order, m.file)).or_default().push(index);
    }
    let facts: Vec<&FileFacts> = files
        .keys()
        .filter_map(|(_, file)| results.facts(*file))
        .collect();
    let modalities: BTreeSet<&str> = facts.iter().map(|f| f.modality.as_str()).collect();
    let series: BTreeSet<&str> = facts.iter().map(|f| f.series_text.as_str()).collect();
    let mut series_text = match series.len() {
        1 => series.first().copied().unwrap_or_default().to_owned(),
        n => format!("{} series", group_thousands(n)),
    };
    if pending {
        series_text.push_str(PENDING);
    }
    let label = match by {
        GroupBy::Value => value,
        GroupBy::Series => {
            let values: BTreeSet<&str> = matches().map(shown_value).collect();
            match values.len() {
                1 => values.first().copied().unwrap_or_default().to_owned(),
                n => count_text(n, "distinct value", "distinct values"),
            }
        }
        GroupBy::File => facts
            .first()
            .map(|f| f.file_name.clone())
            .unwrap_or_default(),
    };
    let children = match by {
        GroupBy::Value | GroupBy::Series => files
            .iter()
            .map(|((_, file), indexes)| {
                let facts = results.facts(*file);
                Child {
                    label: facts.map(|f| f.file_name.clone()).unwrap_or_default(),
                    detail: facts.map(|f| f.position.clone()).unwrap_or_default(),
                    file: *file,
                    pending: indexes.iter().any(|&i| results.matches[i].edited),
                    members: indexes.clone(),
                }
            })
            .collect(),
        GroupBy::File => members
            .iter()
            .map(|&index| {
                let m = &results.matches[index];
                Child {
                    label: format!("{} {} = {}", m.tag, m.keyword, shown_value(m)),
                    detail: String::new(),
                    file: m.file,
                    members: vec![index],
                    pending: m.edited,
                }
            })
            .collect(),
    };
    Group {
        label,
        files: files.len(),
        modality: modalities.into_iter().collect::<Vec<_>>().join(", "),
        series: series_text,
        members,
        children,
        pending,
    }
}

/// The summary row's text: the lead, drawn bold, then the counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The tag and its name when every match shown is of one tag, such as
    /// *(0008,103E) Series Description*; otherwise the text searched for,
    /// in quotes.
    pub lead: String,
    /// *N matches in M files*, then *(filtered from T)* when filters hide
    /// some, then *· D distinct values*.
    pub counts: String,
}

/// The summary row for the matches at `visible`.
pub fn summary(results: &FindResults, visible: &[usize]) -> Summary {
    let shown: Vec<&Match> = visible
        .iter()
        .filter_map(|&i| results.matches.get(i))
        .collect();
    let tags: BTreeSet<&str> = shown.iter().map(|m| m.tag.as_str()).collect();
    let lead = match (tags.len(), shown.first()) {
        (1, Some(m)) => format!("{} {}", m.tag, m.name),
        _ => format!("“{}”", results.query.text.trim()),
    };
    let files: BTreeSet<FileId> = shown.iter().map(|m| m.file).collect();
    let values: BTreeSet<&str> = shown.iter().map(|m| shown_value(m)).collect();
    let mut counts = format!(
        "{} in {}",
        count_text(shown.len(), "match", "matches"),
        count_text(files.len(), "file", "files")
    );
    if shown.len() < results.matches.len() {
        counts.push_str(&format!(
            " (filtered from {})",
            group_thousands(results.matches.len())
        ));
    }
    counts.push_str(&format!(
        " · {}",
        count_text(values.len(), "distinct value", "distinct values")
    ));
    Summary { lead, counts }
}

/// The status bar's left text after a search: *Searched 1,251 files across
/// 1 patient*, then *in 0.4 s* when the time is known.
pub fn status_text(results: &FindResults, elapsed: Option<Duration>) -> String {
    let mut text = format!(
        "Searched {} across {}",
        count_text(results.files_searched, "file", "files"),
        count_text(results.patients, "patient", "patients")
    );
    if let Some(elapsed) = elapsed {
        text.push_str(&format!(" in {:.1} s", elapsed.as_secs_f64()));
    }
    text
}

/// The status bar's warning: how many matched values have a pending edit,
/// or nothing when none has.
pub fn pending_text(results: &FindResults) -> String {
    match results.matches.iter().filter(|m| m.edited).count() {
        0 => String::new(),
        1 => "1 value has a pending edit".to_owned(),
        n => format!("{} values have pending edits", group_thousands(n)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::{EditSource, NoEdits};
    use crate::tags::NodePath;
    use crate::tree::build;
    use crate::tree::tests::{files_of, workspace_of};
    use crate::workspace::Workspace;
    use test_corpus::{CORPUS_PATIENT, SECOND_PATIENT};

    fn workspace() -> Workspace {
        workspace_of(&[("p", &files_of(31, &CORPUS_PATIENT))])
    }

    fn find_with(workspace: &Workspace, text: &str, edits: &dyn EditSource) -> FindResults {
        let query = FindQuery {
            text: text.to_owned(),
            ..FindQuery::default()
        };
        search(workspace, &build(workspace), &query, edits).unwrap()
    }

    fn find(workspace: &Workspace, text: &str) -> FindResults {
        find_with(workspace, text, &NoEdits)
    }

    fn all(results: &FindResults) -> Vec<usize> {
        (0..results.matches.len()).collect()
    }

    #[test]
    fn value_is_the_default_grouping() {
        assert_eq!(GroupBy::default(), GroupBy::Value);
    }

    #[test]
    fn by_value_groups_come_most_files_first_and_list_their_files() {
        let workspace = workspace();
        let results = find(&workspace, "SeriesDescription");
        let groups = groups(&results, &all(&results), GroupBy::Value);
        let rows: Vec<(&str, usize, &str, &str)> = groups
            .iter()
            .map(|g| {
                (
                    g.label.as_str(),
                    g.files,
                    g.modality.as_str(),
                    g.series.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows[..3],
            [
                ("CT-Sim", 3, "CT", "SYN1 · CT-Sim"),
                ("CBCT Fx1", 2, "CT", "SYN1 · CBCT Fx1"),
                ("CBCT Fx2", 2, "CT", "SYN1 · CBCT Fx2"),
            ]
        );
        let children: Vec<(&str, &str)> = groups[0]
            .children
            .iter()
            .map(|c| (c.label.as_str(), c.detail.as_str()))
            .collect();
        assert_eq!(
            children,
            [
                ("ct-001.dcm", "instance 1 of 3"),
                ("ct-002.dcm", "instance 2 of 3"),
                ("ct-003.dcm", "instance 3 of 3"),
            ]
        );
        assert!(groups.iter().all(|g| !g.pending));
        let members: usize = groups.iter().map(|g| g.members.len()).sum();
        assert_eq!(members, results.matches.len());
    }

    #[test]
    fn an_empty_value_is_its_own_group() {
        let workspace = workspace();
        // Referring Physician's Name is present and empty in every file.
        let results = find(&workspace, "ReferringPhysicianName");
        let groups = groups(&results, &all(&results), GroupBy::Value);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, EMPTY);
        assert_eq!(groups[0].files, results.files_searched);
        assert_eq!(groups[0].series, "6 series");
        assert_eq!(groups[0].modality, "CT, RTDOSE, RTPLAN, RTSTRUCT");
    }

    #[test]
    fn by_series_groups_follow_the_tree_and_list_their_files() {
        let workspace = workspace();
        let results = find(&workspace, "InstanceNumber");
        let groups = groups(&results, &all(&results), GroupBy::Series);
        let series: Vec<&str> = groups.iter().map(|g| g.series.as_str()).collect();
        assert_eq!(series[0], "SYN1 · CT-Sim");
        // The CT, the two CBCTs and the dose: the structure set and the
        // plan have no Instance Number.
        assert_eq!(groups.len(), 4);
        // Three CT slices, three values.
        assert_eq!(groups[0].label, "3 distinct values");
        assert_eq!(groups[0].files, 3);
        assert_eq!(groups[0].children.len(), 3);
        assert_eq!(groups[0].children[1].detail, "instance 2 of 3");
    }

    #[test]
    fn by_file_each_group_lists_its_matches() {
        let workspace = workspace();
        let results = find(&workspace, "PatientName");
        let groups = groups(&results, &all(&results), GroupBy::File);
        assert_eq!(groups.len(), results.files_searched);
        assert_eq!(groups[0].label, "ct-001.dcm");
        assert_eq!(groups[0].files, 1);
        assert_eq!(groups[0].series, "SYN1 · CT-Sim");
        assert_eq!(groups[0].children.len(), 1);
        assert_eq!(
            groups[0].children[0].label,
            "(0010,0010) PatientName = SYNTHETIC^CORPUS"
        );
        assert_eq!(groups[0].children[0].members, groups[0].members);
    }

    #[test]
    fn groups_hold_only_the_visible_matches() {
        let workspace = workspace();
        let results = find(&workspace, "SeriesDescription");
        let groups = groups(&results, &[0, 1], GroupBy::Value);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members, [0, 1]);
        assert_eq!(groups[0].files, 2);
    }

    struct AllEdited;

    impl EditSource for AllEdited {
        fn is_edited(&self, _file: FileId, path: &NodePath) -> bool {
            path.levels[0].tag == 0x0008_103E
        }
    }

    #[test]
    fn a_group_with_a_pending_edit_says_so() {
        let workspace = workspace();
        let results = find_with(&workspace, "SeriesDescription", &AllEdited);
        let groups = groups(&results, &all(&results), GroupBy::Value);
        assert!(groups[0].pending);
        assert_eq!(groups[0].series, "SYN1 · CT-Sim · pending");
        assert!(groups[0].children.iter().all(|c| c.pending));
        assert_eq!(
            pending_text(&results),
            format!("{} values have pending edits", results.matches.len())
        );
    }

    #[test]
    fn the_summary_names_one_tag_and_says_when_filters_hide_matches() {
        let workspace = workspace();
        let results = find(&workspace, "SeriesDescription");
        let total = results.matches.len();
        let all = summary(&results, &all(&results));
        assert_eq!(all.lead, "(0008,103E) Series Description");
        assert_eq!(
            all.counts,
            format!("{total} matches in {total} files · 3 distinct values")
        );
        let some = summary(&results, &[0]);
        assert_eq!(
            some.counts,
            format!("1 match in 1 file (filtered from {total}) · 1 distinct value")
        );
        // Several tags: the text searched for, in quotes.
        let results = find(&workspace, "Series");
        assert_eq!(
            summary(&results, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]).lead,
            "“Series”"
        );
    }

    #[test]
    fn counts_have_grouped_thousands() {
        let workspace = workspace();
        let mut results = find(&workspace, "PatientName");
        let first = results.matches[0].clone();
        results.matches = vec![first; 1_251];
        let visible: Vec<usize> = (0..1_239).collect();
        assert_eq!(
            summary(&results, &visible).counts,
            "1,239 matches in 1 file (filtered from 1,251) · 1 distinct value"
        );
    }

    #[test]
    fn the_status_says_what_was_searched_and_how_long_it_took() {
        let workspace = workspace_of(&[
            ("p", &files_of(32, &CORPUS_PATIENT)),
            ("q", &files_of(33, &SECOND_PATIENT)),
        ]);
        let results = find(&workspace, "PatientName");
        assert_eq!(
            status_text(&results, None),
            "Searched 20 files across 2 patients"
        );
        assert_eq!(
            status_text(&results, Some(Duration::from_millis(420))),
            "Searched 20 files across 2 patients in 0.4 s"
        );
        let one = find(&workspace_of(&[("p", &files_of(34, &CORPUS_PATIENT))]), "x");
        assert_eq!(
            status_text(&one, None),
            "Searched 10 files across 1 patient"
        );
    }

    #[test]
    fn the_pending_text_counts_edited_values() {
        let workspace = workspace();
        let mut results = find(&workspace, "PatientName");
        assert_eq!(pending_text(&results), "");
        results.matches[0].edited = true;
        assert_eq!(pending_text(&results), "1 value has a pending edit");
    }
}
