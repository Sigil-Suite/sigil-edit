// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! *Export CSV* (requirement 3.7): the selected results as CSV, one row per
//! match with its file, tag, keyword and value. The caller writes the text
//! where the user chose; nothing here touches the disk.

use crate::workspace::Workspace;

use super::results::FindResults;

/// The CSV header.
pub const HEADER: [&str; 4] = ["File", "Tag", "Keyword", "Value"];

/// The matches of `results` at `selected`, in that order, as CSV: the
/// [`HEADER`], then per match the file's location as the app shows it
/// (`<archive> › <entry>` for a zip entry), the tag `(gggg,eeee)`, the
/// keyword and the value as the Value column shows it. Indexes out of range
/// are left out.
pub fn csv(workspace: &Workspace, results: &FindResults, selected: &[usize]) -> String {
    let mut writer = csv::Writer::from_writer(Vec::new());
    // Writing to memory cannot fail.
    let _ = writer.write_record(HEADER);
    for m in selected
        .iter()
        .filter_map(|&index| results.matches.get(index))
    {
        let file = workspace
            .get(m.file)
            .map(|open| open.location.to_string())
            .unwrap_or_default();
        let _ = writer.write_record([file.as_str(), &m.tag, &m.keyword, &m.value]);
    }
    let bytes = writer.into_inner().unwrap_or_default();
    String::from_utf8(bytes).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::NoEdits;
    use crate::find::query::FindQuery;
    use crate::find::results::search;
    use crate::open::{LoadBatch, Loaded};
    use crate::tree::build;
    use crate::tree::tests::{files_of, workspace_of};
    use crate::workspace::Location;
    use sigiledit_dicom::{LoadMode, parse_bytes};
    use std::path::PathBuf;
    use test_corpus::CORPUS_PATIENT;

    fn find(workspace: &Workspace, text: &str) -> FindResults {
        let query = FindQuery {
            text: text.to_owned(),
            ..FindQuery::default()
        };
        search(workspace, &build(workspace), &query, &NoEdits).unwrap()
    }

    fn records(text: &str) -> Vec<Vec<String>> {
        csv::Reader::from_reader(text.as_bytes())
            .records()
            .map(|r| r.unwrap().iter().map(str::to_owned).collect())
            .collect()
    }

    #[test]
    fn one_row_per_selected_match_after_the_header() {
        let workspace = workspace_of(&[("p", &files_of(21, &CORPUS_PATIENT))]);
        let results = find(&workspace, "PatientName");
        let text = csv(&workspace, &results, &[2, 0, 99]);
        assert!(text.starts_with("File,Tag,Keyword,Value\n"), "{text}");
        let rows = records(&text);
        assert_eq!(rows.len(), 2);
        for (row, index) in rows.iter().zip([2, 0]) {
            let m = &results.matches[index];
            let location = workspace.get(m.file).unwrap().location.to_string();
            assert_eq!(
                row,
                &[location, m.tag.clone(), m.keyword.clone(), m.value.clone()]
            );
        }
        assert_eq!(rows[0][1], "(0010,0010)");
        assert_eq!(rows[0][2], "PatientName");
        assert_eq!(rows[0][3], "SYNTHETIC^CORPUS");
        assert_eq!(csv(&workspace, &results, &[]), "File,Tag,Keyword,Value\n");
    }

    #[test]
    fn commas_quotes_and_zip_entries_are_written_as_csv() {
        let files = files_of(22, &CORPUS_PATIENT);
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: vec![Loaded {
                location: Location::ZipEntry {
                    archive: PathBuf::from("/data/a, \"b\".zip"),
                    entry: "ct/ct-001.dcm".to_owned(),
                },
                file: parse_bytes(&files[0].bytes, LoadMode::HeaderFirst).unwrap(),
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: PathBuf::from("/data"),
            dicomdirs: Vec::new(),
        });
        let results = find(&workspace, "ImageType");
        assert_eq!(results.matches.len(), 1);
        let text = csv(&workspace, &results, &[0]);
        let line = text.lines().nth(1).unwrap();
        assert!(
            line.starts_with("\"/data/a, \"\"b\"\".zip › ct/ct-001.dcm\","),
            "{line}"
        );
        let rows = records(&text);
        assert_eq!(rows[0][0], "/data/a, \"b\".zip › ct/ct-001.dcm");
        assert_eq!(rows[0][3], "ORIGINAL\\PRIMARY\\AXIAL");
    }
}
