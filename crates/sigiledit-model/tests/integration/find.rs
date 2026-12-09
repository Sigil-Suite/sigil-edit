// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 3.7 (#543), on a real folder: Find in
//! all files with each match option, and with private tags off and on.
//!
//! Each test opens the Find session from a temporary folder of its own and
//! checks that searching wrote nothing there and changed no open file.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sigiledit_dicom::DicomFile;
use sigiledit_model::find::{FindQuery, FindResults, search};
use sigiledit_model::{NoEdits, StdFs, Workspace, build_tree};
use test_corpus::{DEFAULT_SEED, FIND_PRIVATE_VALUE, FIND_ROI_NAMES, find_session, write_files};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-find-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut BTreeSet<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.0, &mut out);
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The Find session written to a folder for `test` and opened from it.
fn open(test: &str) -> (TempDir, Workspace) {
    let dir = TempDir::new(test);
    write_files(find_session(DEFAULT_SEED), dir.path()).unwrap();
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    (dir, workspace)
}

/// Searches `workspace` for `query`, checking that nothing changed: not the
/// folder, and not an open file.
fn find(dir: &TempDir, workspace: &Workspace, query: &FindQuery) -> FindResults {
    let files_before = dir.snapshot();
    let open_before: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
    let results = search(workspace, &build_tree(workspace), query, &NoEdits).unwrap();
    assert_eq!(dir.snapshot(), files_before, "searching wrote to disk");
    let open_after: Vec<DicomFile> = workspace.files().iter().map(|f| f.file.clone()).collect();
    assert_eq!(open_after, open_before, "searching changed a file");
    assert_eq!(results.files_searched, workspace.files().len());
    results
}

/// The values matched, in order.
fn values(results: &FindResults) -> Vec<&str> {
    results.matches.iter().map(|m| m.value.as_str()).collect()
}

/// When the user searches all files for `text` with one option on.
fn query(text: &str, option: impl FnOnce(&mut FindQuery)) -> FindQuery {
    let mut query = FindQuery {
        text: text.to_owned(),
        ..FindQuery::default()
    };
    option(&mut query);
    query
}

// @req-3.7 @integration
// Scenario Outline: Find supports its match options
//   | Prostate | match case | contain "Prostate" with that case |
#[test]
fn match_case_returns_only_values_with_that_case() {
    let (dir, workspace) = open("match-case");
    let results = find(
        &dir,
        &workspace,
        &query("Prostate", |q| q.match_case = true),
    );
    assert_eq!(values(&results), ["Prostate"]);
    assert!(values(&results).iter().all(|v| v.contains("Prostate")));
    // Without it, every case is found.
    let any_case = find(&dir, &workspace, &query("Prostate", |_| {}));
    assert_eq!(
        values(&any_case),
        ["Prostate", "prostate_bed", "PROSTATE_LN"]
    );
}

// @req-3.7 @integration
// Scenario Outline: Find supports its match options
//   | PTV | whole word | contain "PTV" as a whole word |
#[test]
fn whole_word_returns_only_values_with_the_whole_word() {
    let (dir, workspace) = open("whole-word");
    let results = find(&dir, &workspace, &query("PTV", |q| q.whole_word = true));
    let found = values(&results);
    assert!(!found.is_empty());
    assert!(
        found.iter().all(|v| v
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|word| word.eq_ignore_ascii_case("PTV"))),
        "{found:?}"
    );
    for name in ["PTV", "CTV PTV"] {
        assert!(found.contains(&name), "{name} is found");
    }
    for name in ["PTV_1", "PTV_12", "PTV_boost", "PTVeval"] {
        assert!(!found.contains(&name), "{name} is not found");
    }
    // Without it, every ROI name holding PTV is found.
    let anywhere = find(&dir, &workspace, &query("PTV", |_| {}));
    let roi_names: BTreeSet<&str> = FIND_ROI_NAMES
        .iter()
        .copied()
        .filter(|name| name.contains("PTV"))
        .collect();
    let found: BTreeSet<&str> = values(&anywhere).into_iter().collect();
    assert!(roi_names.is_subset(&found), "{found:?}");
}

// @req-3.7 @integration
// Scenario Outline: Find supports its match options
//   | ^PTV_\d+$ | regex | match the expression |
#[test]
fn a_regular_expression_returns_only_values_it_matches() {
    let (dir, workspace) = open("regex");
    let results = find(&dir, &workspace, &query(r"^PTV_\d+$", |q| q.regex = true));
    assert_eq!(values(&results), ["PTV_1", "PTV_12"]);
    assert!(results.matches.iter().all(|m| m.tag == "(3006,0026)"));
}

// @req-3.7 @integration
// Scenario: Private tags are searched only when asked
#[test]
fn private_tags_are_searched_only_when_asked() {
    let (dir, workspace) = open("private");
    // Given a value that occurs only in a private element; when the user
    // searches for it with private tags off, then there are no results.
    let off = find(&dir, &workspace, &query(FIND_PRIVATE_VALUE, |_| {}));
    assert!(off.matches.is_empty(), "{:?}", values(&off));
    // When the user searches again with private tags on, then the private
    // element is found.
    let on = find(
        &dir,
        &workspace,
        &query(FIND_PRIVATE_VALUE, |q| q.private_tags = true),
    );
    assert_eq!(on.matches.len(), 1);
    let found = &on.matches[0];
    assert_eq!(found.tag, "(0029,1001)");
    assert_eq!(found.value, FIND_PRIVATE_VALUE);
    assert!(found.private);
    let facts = on.facts(found.file).unwrap();
    assert_eq!(facts.modality, "RTPLAN");
    assert_eq!(facts.file_name, "rtplan-01.dcm");
}
