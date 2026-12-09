// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Find and replace (requirement 4.5): matched text replaced in values
//! across every open file, as one command.
//!
//! - **The replace rule** ([`Replacer::replace`]). The text to find is
//!   matched as Find in all files matches values: *Match case*, *Whole
//!   word* and *Regular expression* build the same expression (3.7). Every
//!   match in a value is replaced. Under *Regular expression*, `$1` and
//!   `${name}` in the replacement stand for the groups matched; otherwise
//!   the replacement is taken as written.
//! - **What is searched.** Every open file, every element at any depth, as
//!   Find in all files lists them; private elements, and everything inside
//!   them, only with *Private tags* on. Only values are matched, never tags
//!   or keywords, and the whole value as an in-place edit starts from it.
//! - **The plan** ([`Workspace::replace_plan`]) says how many values in how
//!   many files will change before anything does. Each new value is checked
//!   as an in-place edit checks it, with no override: one that cannot be
//!   stored is left unchanged and listed with its reason (8.4).
//! - **The command** ([`Workspace::find_replace`]) works the plan out again
//!   from the files as they are, and applies its edits as one
//!   [`CommandKind::FindReplace`] command: one pending entry, one undo.
//!
//! Nothing is written to disk.

use std::collections::BTreeSet;
use std::fmt;

use regex::{NoExpand, Regex};

use crate::bulk::{BlockedValue, Staged, blocked_text, stage};
use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::find::query::{FindError, pattern};
use crate::find::results::is_private;
use crate::tags::{self, TagExpansion, TagRowKind, ValueKind};
use crate::tree::labels::count_text;
use crate::workspace::Workspace;

/// What to replace, with what, and how it is matched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplaceQuery {
    /// The text to find.
    pub find: String,
    /// What each match is replaced with.
    pub replace: String,
    /// *Match case* (*Aa*).
    pub match_case: bool,
    /// *Whole word* (*ab*).
    pub whole_word: bool,
    /// *Regular expression* (*.\**).
    pub regex: bool,
    /// *Private tags*: replace in private elements too. Off by default.
    pub private_tags: bool,
}

/// A [`ReplaceQuery`] ready to replace values with.
#[derive(Clone, Debug)]
pub struct Replacer {
    regex: Regex,
    replacement: String,
    expand: bool,
}

impl Replacer {
    /// The replacer for `query`, or `None` when there is nothing to find:
    /// blank text. An invalid regular expression is an error, worded as
    /// Find in all files words it.
    pub fn new(query: &ReplaceQuery) -> Result<Option<Replacer>, FindError> {
        if query.find.trim().is_empty() {
            return Ok(None);
        }
        Ok(Some(Replacer {
            regex: pattern(&query.find, query.match_case, query.whole_word, query.regex)?,
            replacement: query.replace.clone(),
            expand: query.regex,
        }))
    }

    /// Whether `value` holds a match.
    pub fn is_match(&self, value: &str) -> bool {
        self.regex.is_match(value)
    }

    /// The replace rule: `value` with every match replaced, or `None` when
    /// nothing matched or the result is the same value.
    pub fn replace(&self, value: &str) -> Option<String> {
        if !self.regex.is_match(value) {
            return None;
        }
        let replaced = if self.expand {
            self.regex.replace_all(value, self.replacement.as_str())
        } else {
            self.regex.replace_all(value, NoExpand(&self.replacement))
        };
        (replaced != value).then(|| replaced.into_owned())
    }
}

/// What a replace would do, worked out before anything changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplacePlan {
    /// The edits, one per value that changes, by file in load order.
    pub edits: Vec<Edit>,
    /// Values whose new text cannot be stored, left unchanged.
    pub blocked: Vec<BlockedValue>,
    /// Matched values that cannot be edited in place (a repeated tag, a
    /// file with a deflated transfer syntax and so on), skipped. The
    /// Transfer Syntax UID counts here too: it is edited only in place,
    /// where its warning shows (8.6).
    pub not_editable: usize,
}

impl ReplacePlan {
    /// How many values change.
    pub fn values(&self) -> usize {
        self.edits.len()
    }

    /// How many files change.
    pub fn files(&self) -> usize {
        self.edits
            .iter()
            .map(Edit::file)
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// What the dialog says before anything changes: *12 values in 4 files
    /// will change*, then what is left unchanged or skipped, each after
    /// ` · `.
    pub fn preview_text(&self) -> String {
        let mut parts = vec![if self.edits.is_empty() {
            "No values will change".to_owned()
        } else {
            format!(
                "{} in {} will change",
                count_text(self.values(), "value", "values"),
                count_text(self.files(), "file", "files")
            )
        }];
        parts.extend(blocked_text(self.blocked.len()));
        if self.not_editable > 0 {
            parts.push(if self.not_editable == 1 {
                "1 can't be edited in place and is skipped".to_owned()
            } else {
                format!(
                    "{} can't be edited in place and are skipped",
                    self.not_editable
                )
            });
        }
        parts.join(" · ")
    }
}

/// Why a replace was not applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplaceError {
    /// The text to find is not a valid regular expression.
    Find(FindError),
    /// No value would change.
    NothingToReplace,
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for ReplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplaceError::Find(error) => write!(f, "{error}"),
            ReplaceError::NothingToReplace => {
                f.write_str("No value would change. Nothing was replaced.")
            }
            ReplaceError::Apply(error) => {
                write!(f, "Can't be replaced: {error}. Nothing was replaced.")
            }
        }
    }
}

impl std::error::Error for ReplaceError {}

impl Workspace {
    /// What replacing `query` in every open file would do. Reads the files
    /// and changes nothing. Blank text to find plans nothing; an invalid
    /// regular expression is an error.
    pub fn replace_plan(&self, query: &ReplaceQuery) -> Result<ReplacePlan, FindError> {
        let mut plan = ReplacePlan::default();
        let Some(replacer) = Replacer::new(query)? else {
            return Ok(plan);
        };
        for open in self.files() {
            let mut everything = TagExpansion::new();
            everything.expand_all(&open.file);
            for row in tags::rows(&open.file, &everything, self.private_dictionaries()) {
                if row.kind != TagRowKind::Element || row.value_kind != ValueKind::Plain {
                    continue;
                }
                let private = row.path.levels.iter().any(|level| is_private(level.tag));
                if private && !query.private_tags {
                    continue;
                }
                let target = match self.edit_target(open.id, &row.path) {
                    Ok(target) if target.warning().is_none() => target,
                    _ => {
                        if replacer.is_match(&row.value) {
                            plan.not_editable += 1;
                        }
                        continue;
                    }
                };
                let Some(new) = replacer.replace(&target.text) else {
                    continue;
                };
                match stage(&target, &new) {
                    Staged::Edit(edit) => plan.edits.push(edit),
                    Staged::Unchanged => {}
                    Staged::Blocked(reason) => {
                        plan.blocked.push(self.blocked_value(&target, reason));
                    }
                }
            }
        }
        Ok(plan)
    }

    /// Replaces `query` in every open file, as [`Workspace::replace_plan`]
    /// works it out from the files as they are now, as one
    /// [`CommandKind::FindReplace`] command asked for by `source`, and
    /// returns it: one pending entry that one undo removes. Values whose new
    /// text cannot be stored are left unchanged. Refused, changing nothing,
    /// for an invalid regular expression or when no value would change.
    /// Nothing is written to disk.
    pub fn find_replace(
        &mut self,
        query: &ReplaceQuery,
        source: Source,
    ) -> Result<&Command, ReplaceError> {
        let plan = self.replace_plan(query).map_err(ReplaceError::Find)?;
        if plan.edits.is_empty() {
            return Err(ReplaceError::NothingToReplace);
        }
        self.apply(CommandKind::FindReplace, plan.edits, source)
            .map_err(ReplaceError::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::{FindQuery, Matcher};
    use crate::tree::tests::workspace_of;
    use sigiledit_dicom::{DicomFile, ElementPath, Value};
    use test_corpus::{DEFAULT_SEED, FIND_PRIVATE_VALUE, find_session};

    fn query(find: &str, replace: &str) -> ReplaceQuery {
        ReplaceQuery {
            find: find.to_owned(),
            replace: replace.to_owned(),
            ..ReplaceQuery::default()
        }
    }

    fn replacer(query: &ReplaceQuery) -> Replacer {
        Replacer::new(query).unwrap().expect("a replacer")
    }

    fn replaced(query: &ReplaceQuery, value: &str) -> Option<String> {
        replacer(query).replace(value)
    }

    // @req-4.5 @unit: every match in a value is replaced.
    #[test]
    fn every_match_in_a_value_is_replaced() {
        assert_eq!(
            replaced(&query("PTV_OLD", "PTV_NEW"), "PTV_OLD + PTV_OLD"),
            Some("PTV_NEW + PTV_NEW".to_owned())
        );
        assert_eq!(
            replaced(&query("OLD", "NEW"), "PTV_OLD review"),
            Some("PTV_NEW review".to_owned())
        );
    }

    // @req-4.5 @unit: case is ignored unless Match case.
    #[test]
    fn case_is_ignored_unless_match_case() {
        let loose = query("prostate", "Bed");
        assert_eq!(replaced(&loose, "PROSTATE_LN"), Some("Bed_LN".to_owned()));
        let strict = ReplaceQuery {
            match_case: true,
            ..loose
        };
        assert_eq!(replaced(&strict, "PROSTATE_LN"), None);
        assert_eq!(
            replaced(&strict, "prostate_bed"),
            Some("Bed_bed".to_owned())
        );
    }

    // @req-4.5 @unit: whole word matches as Find in all files does.
    #[test]
    fn whole_word_matches_as_find_does() {
        let whole = ReplaceQuery {
            whole_word: true,
            ..query("PTV", "X")
        };
        assert_eq!(replaced(&whole, "CTV PTV"), Some("CTV X".to_owned()));
        assert_eq!(replaced(&whole, "PTV"), Some("X".to_owned()));
        assert_eq!(replaced(&whole, "PTV_1"), None);
        assert_eq!(replaced(&whole, "PTVeval"), None);
        // The same values Find's matcher matches.
        let find = Matcher::new(&FindQuery {
            text: "PTV".to_owned(),
            tag_numbers: false,
            keywords: false,
            whole_word: true,
            ..FindQuery::default()
        })
        .unwrap()
        .unwrap();
        for value in test_corpus::FIND_ROI_NAMES {
            let mut row =
                crate::find::query::tests::element("(3006,0026)", "ROIName", "ROI Name", value);
            row.value = value.to_owned();
            assert_eq!(
                find.matches(&row),
                replacer(&whole).is_match(value),
                "{value}"
            );
        }
    }

    // @req-4.5 @unit: a regular expression's groups expand; otherwise `$1`
    // is plain text, as are the expression's metacharacters.
    #[test]
    fn groups_expand_only_under_regular_expression() {
        let regex = ReplaceQuery {
            regex: true,
            ..query(r"^PTV_(\d+)$", "GTV_$1")
        };
        assert_eq!(replaced(&regex, "PTV_12"), Some("GTV_12".to_owned()));
        assert_eq!(replaced(&regex, "PTV_boost"), None);
        let named = ReplaceQuery {
            regex: true,
            ..query(r"(?P<n>\d+)", "#${n}")
        };
        assert_eq!(replaced(&named, "PTV_1"), Some("PTV_#1".to_owned()));
        let literal = query("PTV", "$1");
        assert_eq!(replaced(&literal, "PTV_1"), Some("$1_1".to_owned()));
        let plain = query("a.b", "x");
        assert_eq!(replaced(&plain, "axb"), None);
        assert_eq!(replaced(&plain, "a.b"), Some("x".to_owned()));
    }

    // @req-4.5 @unit: no match, or the same value, changes nothing; blank
    // text has nothing to find; an invalid expression is Find's error.
    #[test]
    fn no_match_or_the_same_value_or_blank_text_changes_nothing() {
        assert_eq!(replaced(&query("PTV", "X"), "CTV"), None);
        assert_eq!(replaced(&query("ptv", "PTV"), "PTV"), None);
        assert!(Replacer::new(&query("  ", "X")).unwrap().is_none());
        let invalid = ReplaceQuery {
            regex: true,
            ..query("PTV_(", "X")
        };
        let error = Replacer::new(&invalid).unwrap_err();
        let find_error = Matcher::new(&FindQuery {
            text: "PTV_(".to_owned(),
            regex: true,
            ..FindQuery::default()
        })
        .unwrap_err();
        assert_eq!(error, find_error);
        assert!(
            error
                .to_string()
                .starts_with("Not a valid regular expression: ")
        );
    }

    fn session() -> Workspace {
        let files = find_session(DEFAULT_SEED);
        workspace_of(&[("p", &files)])
    }

    fn files(workspace: &Workspace) -> Vec<DicomFile> {
        workspace.files().iter().map(|f| f.file.clone()).collect()
    }

    // @req-4.5 @unit: the plan counts the values and the files; blank text
    // and a bad expression plan nothing.
    #[test]
    fn the_plan_counts_values_and_files() {
        let workspace = session();
        // Institution Name is SYNTHETIC in every file.
        let plan = workspace.replace_plan(&query("SYNTHETIC", "SITE")).unwrap();
        let count = workspace.files().len();
        assert!(plan.files() == count, "{} of {count}", plan.files());
        assert!(plan.values() >= count);
        assert_eq!(
            plan.preview_text(),
            format!("{} values in {count} files will change", plan.values())
        );
        let none = workspace.replace_plan(&query("NO-SUCH-TEXT", "X")).unwrap();
        assert_eq!(none.values(), 0);
        assert_eq!(none.preview_text(), "No values will change");
        assert_eq!(
            workspace.replace_plan(&query("", "X")).unwrap(),
            ReplacePlan::default()
        );
        assert!(
            workspace
                .replace_plan(&ReplaceQuery {
                    regex: true,
                    ..query("(", "X")
                })
                .is_err()
        );
    }

    // @req-4.5 @unit: a private value is replaced only with Private tags on.
    #[test]
    fn private_values_are_replaced_only_with_private_tags() {
        let workspace = session();
        let off = workspace
            .replace_plan(&query(FIND_PRIVATE_VALUE, "X"))
            .unwrap();
        assert_eq!(off.values(), 0);
        let on = workspace
            .replace_plan(&ReplaceQuery {
                private_tags: true,
                ..query(FIND_PRIVATE_VALUE, "X")
            })
            .unwrap();
        assert_eq!(on.values(), 1);
        assert_eq!(on.edits[0].path(), &ElementPath::top(0x0029_1001));
    }

    /// The text of every element with `tag` at any depth of `file`.
    fn texts(file: &DicomFile, tag: u32) -> Vec<String> {
        fn walk(data_set: &sigiledit_dicom::DataSet, tag: u32, out: &mut Vec<String>) {
            for element in &data_set.elements {
                match &element.value {
                    Value::Sequence(sequence) => {
                        for item in &sequence.items {
                            walk(&item.data_set, tag, out);
                        }
                    }
                    Value::Bytes(bytes) if element.tag == tag => {
                        out.push(String::from_utf8_lossy(bytes).trim_end().to_owned());
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&file.body, tag, &mut out);
        out
    }

    // @req-4.5 @req-8.4 @unit: a new value too long for its VR is blocked,
    // has no edit, and its element is left unchanged; the rest change as one
    // command that one undo removes.
    #[test]
    fn a_value_too_long_for_its_vr_is_blocked_and_the_rest_undo_as_one() {
        let mut workspace = session();
        let before = files(&workspace);
        let query = ReplaceQuery {
            match_case: true,
            whole_word: true,
            ..query("PTV", "PLANNING_TARGET_VOLUME")
        };
        let plan = workspace.replace_plan(&query).unwrap();
        // ROI Names PTV and CTV PTV (LO) change; RT ROI Interpreted Type PTV
        // (CS, up to 16 characters) cannot.
        assert_eq!(plan.values(), 2);
        assert_eq!(plan.files(), 1);
        assert_eq!(plan.blocked.len(), 1);
        assert!(
            plan.blocked[0].label.starts_with("RT ROI Interpreted Type"),
            "{:?}",
            plan.blocked[0]
        );
        assert_eq!(plan.blocked[0].file_name, "rtstruct-01.dcm");
        assert_eq!(
            plan.preview_text(),
            "2 values in 1 file will change · 1 value can't be stored and stays unchanged"
        );
        let command = workspace
            .find_replace(&query, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::FindReplace);
        assert_eq!(command.description.title, "Replace in 2 values");
        assert_eq!(workspace.pending().len(), 1);
        let rtstruct = workspace
            .files()
            .iter()
            .find(|f| f.location.file_name() == "rtstruct-01.dcm")
            .unwrap();
        let names = texts(&rtstruct.file, 0x3006_0026);
        assert!(names.contains(&"PLANNING_TARGET_VOLUME".to_owned()));
        assert!(names.contains(&"CTV PLANNING_TARGET_VOLUME".to_owned()));
        assert!(names.contains(&"PTV_1".to_owned()));
        assert_eq!(texts(&rtstruct.file, 0x3006_00A4), ["PTV"]);
        workspace.undo().unwrap();
        assert_eq!(files(&workspace), before);
        assert!(workspace.pending().is_empty());
    }

    // @req-8.6 @unit: the Transfer Syntax UID is edited only in place, with
    // its warning: a replace counts it as not editable and changes none.
    #[test]
    fn a_replace_leaves_the_transfer_syntax_uid_alone() {
        let workspace = session();
        let plan = workspace
            .replace_plan(&ReplaceQuery {
                match_case: true,
                ..query("1.2.840.10008.1.2.1", "1.2.840.10008.1.2.2")
            })
            .unwrap();
        let transfer_syntax = ElementPath::top(0x0002_0010);
        assert!(plan.edits.iter().all(|e| e.path() != &transfer_syntax));
        assert!(
            plan.not_editable >= workspace.files().len(),
            "{} not editable",
            plan.not_editable
        );
    }

    // @req-4.5 @unit: nothing to replace is refused, and nothing is
    // pending.
    #[test]
    fn nothing_to_replace_is_refused() {
        let mut workspace = session();
        let before = files(&workspace);
        assert_eq!(
            workspace.find_replace(&query("NO-SUCH-TEXT", "X"), Source::User),
            Err(ReplaceError::NothingToReplace)
        );
        assert!(matches!(
            workspace.find_replace(
                &ReplaceQuery {
                    regex: true,
                    ..query("(", "X")
                },
                Source::User
            ),
            Err(ReplaceError::Find(_))
        ));
        assert!(workspace.pending().is_empty());
        assert_eq!(files(&workspace), before);
    }
}
