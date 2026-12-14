// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 7.1 (#567) and 7.4 (#570), on the
//! synthetic patient written to a real folder: the de-identification engine
//! applies PS3.15 Table E.1-1 attribute by attribute, with its options and a
//! date offset, to copies of the open files, leaving the workspace, the
//! files on disk and the pixel data unchanged.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use sigiledit_dicom::{DataSet, DicomFile, Element, ElementPath, LoadMode, PathStep, Value};
use sigiledit_model::deid::{DeidOptions, Rule, resolve_at};
use sigiledit_model::{
    DeidAction, DeidChange, DeidResult, Replacements, StdFs, Workspace, deidentify,
};
use sigiledit_standard::DeidOption;
use test_corpus::{DEFAULT_SEED, generate};

/// (0010,0010) Patient's Name.
const PATIENT_NAME: u32 = 0x0010_0010;
/// (0010,0020) Patient ID.
const PATIENT_ID: u32 = 0x0010_0020;
/// (0010,0030) Patient's Birth Date.
const BIRTH_DATE: u32 = 0x0010_0030;
/// (7FE0,0010) Pixel Data.
const PIXEL_DATA: u32 = 0x7FE0_0010;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-deidentify-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Every file under the folder with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        let mut out = BTreeSet::new();
        for entry in std::fs::read_dir(&self.0).unwrap() {
            let path = entry.unwrap().path();
            out.insert((path.clone(), std::fs::read(&path).unwrap()));
        }
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The synthetic patient's good files, opened from a folder of their own.
fn open_patient(test: &str) -> (TempDir, Workspace) {
    let dir = TempDir::new(test);
    let corpus = generate(DEFAULT_SEED);
    for (entry, file) in corpus.manifest.files.iter().zip(&corpus.files) {
        if entry.variant == "good" {
            let name = entry.file.rsplit('/').next().unwrap();
            std::fs::write(dir.path().join(name), &file.bytes).unwrap();
        }
    }
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert!(workspace.files().len() > 5);
    (dir, workspace)
}

/// The open files, as the engine takes them.
fn files_of(workspace: &Workspace) -> Vec<DicomFile> {
    workspace.files().iter().map(|f| f.file.clone()).collect()
}

/// A value without its padding.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_matches(|c| c == '\0' || c == ' ')
        .to_owned()
}

/// Every element of `set` and of the items in it, with its path, the first
/// of each tag in each data set only (what a path addresses). Sequences for
/// which `enter` says no are listed but not entered.
fn walk<'a>(
    set: &'a DataSet,
    steps: &[PathStep],
    enter: &mut dyn FnMut(&ElementPath, &Element) -> bool,
    out: &mut Vec<(ElementPath, &'a Element)>,
) {
    let mut seen = HashSet::new();
    for element in &set.elements {
        if !seen.insert(element.tag) {
            continue;
        }
        let path = ElementPath::nested(steps.to_vec(), element.tag);
        out.push((path.clone(), element));
        if let Value::Sequence(sequence) = &element.value
            && enter(&path, element)
        {
            for (item, contents) in sequence.items.iter().enumerate() {
                let mut inner = steps.to_vec();
                inner.push(PathStep {
                    sequence: element.tag,
                    item,
                });
                walk(&contents.data_set, &inner, enter, out);
            }
        }
    }
}

/// Every element of `file`, meta group first, as [`walk`] lists them.
fn elements<'a>(
    file: &'a DicomFile,
    enter: &mut dyn FnMut(&ElementPath, &Element) -> bool,
) -> Vec<(ElementPath, &'a Element)> {
    let mut out = Vec::new();
    walk(&file.meta, &[], enter, &mut out);
    walk(&file.body, &[], enter, &mut out);
    out
}

/// The change at `path` of file `file`; every element with a row has one.
fn change_at<'r>(result: &'r DeidResult, file: usize, path: &ElementPath) -> &'r DeidChange {
    let found: Vec<&DeidChange> = result
        .changes_for(file)
        .filter(|change| change.path == *path)
        .collect();
    assert_eq!(found.len(), 1, "file {file} {path:?}");
    found[0]
}

/// The top-level text of `tag` in `file`'s body.
fn top(file: &DicomFile, tag: u32) -> Option<String> {
    match &file.body.get(tag)?.value {
        Value::Bytes(bytes) => Some(text(bytes)),
        _ => None,
    }
}

/// Every plain value of `file` at any depth, meta group included.
fn every_value(file: &DicomFile) -> Vec<&[u8]> {
    elements(file, &mut |_, _| true)
        .into_iter()
        .filter_map(|(_, element)| match &element.value {
            Value::Bytes(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Checks that every element of the input with a row got the action
/// [`resolve_at`] gives, and that the output shows it; and that every
/// element with a row found in the output was handled by that action.
fn assert_table_applied(input: &[DicomFile], result: &DeidResult, options: &DeidOptions) {
    for (index, (before, after)) in input.iter().zip(&result.files).enumerate() {
        let mut handled = 0;
        let mut enter = |path: &ElementPath, element: &Element| {
            resolve_at(before, path, element.vr, options)
                .is_none_or(|r| !matches!(r.rule, Rule::Remove | Rule::Empty))
        };
        for (path, element) in elements(before, &mut enter) {
            if element.tag == PIXEL_DATA {
                continue;
            }
            let Some(resolved) = resolve_at(before, &path, element.vr, options) else {
                continue;
            };
            let change = change_at(result, index, &path);
            assert_eq!(change.resolved, resolved, "file {index} {path:?}");
            let now = after_element(after, &path);
            let empty = matches!(&element.value, Value::Bytes(b) if text(b).is_empty());
            match (resolved.rule, change.action) {
                (Rule::Keep, DeidAction::Kept) => assert_eq!(now, Some(element)),
                (Rule::Remove, DeidAction::Removed) => assert!(now.is_none(), "{path:?}"),
                (Rule::Empty, DeidAction::Emptied) => match &now.unwrap().value {
                    Value::Bytes(bytes) => assert!(bytes.is_empty(), "{path:?}"),
                    Value::Sequence(sequence) => assert!(sequence.items.is_empty()),
                    other => panic!("{other:?}"),
                },
                (Rule::Dummy, DeidAction::Replaced) => assert_ne!(now, Some(element)),
                (Rule::NewUid, DeidAction::NewUid) => assert_ne!(now, Some(element)),
                (Rule::NewUid | Rule::Shift, DeidAction::Kept) if empty => {}
                (Rule::Shift, DeidAction::Shifted) => {}
                (rule, action) => panic!("file {index} {path:?}: {rule:?} gave {action:?}"),
            }
            handled += 1;
        }
        assert!(handled > 0, "file {index} has no element with a row");
        // Every Table E.1-1 attribute found in the output was handled by
        // the table's action, and none failed.
        for (path, element) in elements(after, &mut |_, _| true) {
            if let Some(resolved) = resolve_at(before, &path, element.vr, options) {
                let change = change_at(result, index, &path);
                assert_eq!(change.resolved, resolved);
                assert!(
                    !matches!(change.action, DeidAction::Removed | DeidAction::Failed(_)),
                    "file {index} {path:?} {:?}",
                    change.action
                );
            }
        }
    }
    assert_eq!(result.failures().count(), 0);
}

fn after_element<'a>(file: &'a DicomFile, path: &ElementPath) -> Option<&'a Element> {
    let in_meta = path.steps.is_empty() && path.tag >> 16 == 0x0002;
    let mut set = if in_meta { &file.meta } else { &file.body };
    for step in &path.steps {
        let Value::Sequence(sequence) = &set.get(step.sequence)?.value else {
            return None;
        };
        set = &sequence.items.get(step.item)?.data_set;
    }
    set.get(path.tag)
}

// @req-7.1 @integration
// Scenario: The basic profile is applied attribute by attribute
#[test]
fn the_basic_profile_is_applied_attribute_by_attribute() {
    // Given the synthetic patient is open
    let (dir, workspace) = open_patient("basic");
    let before_disk = dir.snapshot();
    let input = files_of(&workspace);
    let mut identifiers: BTreeSet<Vec<u8>> = BTreeSet::new();
    for file in &input {
        for tag in [PATIENT_NAME, PATIENT_ID, BIRTH_DATE] {
            if let Some(value) = top(file, tag).filter(|v| !v.is_empty()) {
                identifiers.insert(value.into_bytes());
            }
        }
    }
    assert!(identifiers.len() >= 3, "{identifiers:?}");

    // When the user de-identifies with the Basic Application Level
    // Confidentiality Profile
    let options = DeidOptions::default();
    let result = deidentify(&input, &options, 0, &Replacements::new()).unwrap();
    assert_eq!(result.files.len(), input.len());

    // Then every attribute in PS3.15 Table E.1-1 found in the output was
    // handled by the action the table gives
    assert_table_applied(&input, &result, &options);

    // And the output contains none of the original Patient Name, Patient ID
    // or Patient Birth Date values, at any depth
    for (index, file) in result.files.iter().enumerate() {
        for value in every_value(file) {
            for identifier in &identifiers {
                assert!(
                    !contains(value, identifier),
                    "file {index} still holds {}",
                    String::from_utf8_lossy(identifier)
                );
            }
        }
    }

    // And the workspace and the files on disk are unchanged
    assert_eq!(files_of(&workspace), input);
    assert_eq!(dir.snapshot(), before_disk, "nothing was written");
}

// @req-7.1 @integration
// Scenario Outline: Profile options change the action
#[test]
fn profile_options_keep_what_they_allow() {
    // Given the synthetic patient is open
    let (_dir, workspace) = open_patient("options");
    let input = files_of(&workspace);

    // When the user de-identifies with the Retain Longitudinal Full Dates
    // option, then study, series and content dates are kept
    let full = DeidOptions::with(&[DeidOption::RetainLongitudinalFullDates]);
    let result = deidentify(&input, &full, -30, &Replacements::new()).unwrap();
    assert_table_applied(&input, &result, &full);
    let basic = deidentify(&input, &DeidOptions::default(), 0, &Replacements::new()).unwrap();
    for tag in [0x0008_0020, 0x0008_0021, 0x0008_0023] {
        let mut found = 0;
        for ((before, after), plain) in input.iter().zip(&result.files).zip(&basic.files) {
            if let Some(value) = top(before, tag).filter(|v| !v.is_empty()) {
                assert_eq!(top(after, tag), Some(value.clone()), "{tag:08X}");
                assert_ne!(top(plain, tag), Some(value), "{tag:08X} kept by Basic");
                found += 1;
            }
        }
        assert!(found > 0, "no file has {tag:08X}");
    }

    // When the user de-identifies with the Retain Device Identity option,
    // then device serial number and station name are kept
    let device = DeidOptions::with(&[DeidOption::RetainDeviceIdentity]);
    let result = deidentify(&input, &device, 0, &Replacements::new()).unwrap();
    assert_table_applied(&input, &result, &device);
    let (mut serials, mut stations) = (0, 0);
    for (tag, count) in [(0x0018_1000, &mut serials), (0x0008_1010, &mut stations)] {
        for ((before, after), plain) in input.iter().zip(&result.files).zip(&basic.files) {
            if let Some(value) = top(before, tag).filter(|v| !v.is_empty()) {
                assert_eq!(top(after, tag), Some(value.clone()), "{tag:08X}");
                assert_ne!(top(plain, tag), Some(value), "{tag:08X} kept by Basic");
                *count += 1;
            }
        }
    }
    assert!(serials > 0, "no file has a Device Serial Number");
    assert!(stations > 0, "no file has a Station Name");
}

/// `YYYYMMDD` as a day count, worked out by counting, not by the engine's
/// arithmetic.
fn day_number(date: &str) -> i64 {
    let n = |range: std::ops::Range<usize>| date[range].parse::<i64>().unwrap();
    let (year, month, day) = (n(0..4), n(4..6), n(6..8));
    let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let lengths = |y: i64| {
        [
            31,
            if leap(y) { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ]
    };
    let mut days = 0;
    for y in 1900..year {
        days += if leap(y) { 366 } else { 365 };
    }
    days += lengths(year)[..(month - 1) as usize].iter().sum::<i64>();
    days + day
}

// @req-7.4 @integration
// Scenario: Dates shift by a fixed offset
#[test]
fn dates_shift_by_a_fixed_offset() {
    // Given the synthetic patient is open
    let (dir, workspace) = open_patient("dates");
    let before_disk = dir.snapshot();
    let input = files_of(&workspace);

    // When the user de-identifies with a date offset of -30 days
    let options = DeidOptions::with(&[DeidOption::RetainLongitudinalModifiedDates]);
    let result = deidentify(&input, &options, -30, &Replacements::new()).unwrap();
    assert_table_applied(&input, &result, &options);

    // Then every date and date-time the profile touches is 30 days earlier
    // in every file
    let mut shifted = 0;
    let mut files_shifted = HashSet::new();
    for change in &result.changes {
        if change.resolved.rule != Rule::Shift {
            continue;
        }
        assert!(
            matches!(change.action, DeidAction::Shifted | DeidAction::Kept),
            "{change:?}"
        );
        let before = after_element(&input[change.file], &change.path).unwrap();
        let after = after_element(&result.files[change.file], &change.path).unwrap();
        let (Value::Bytes(old), Value::Bytes(new)) = (&before.value, &after.value) else {
            panic!("{change:?}");
        };
        let (old, new) = (text(old), text(new));
        if old.is_empty() {
            continue;
        }
        for (old, new) in old.split('\\').zip(new.split('\\')) {
            assert_eq!(
                day_number(&new[..8]) - day_number(&old[..8]),
                -30,
                "{old} {new}"
            );
            // And the time of day is unchanged
            assert_eq!(new[8..], old[8..]);
        }
        shifted += 1;
        files_shifted.insert(change.file);
    }
    assert!(shifted > 0);
    assert!(files_shifted.len() > 1);

    // And the intervals between dates are unchanged
    for (index, (before, after)) in input.iter().zip(&result.files).enumerate() {
        let dates: Vec<(i64, i64)> = result
            .changes_for(index)
            .filter(|c| c.action == DeidAction::Shifted)
            .map(|c| {
                let day = |file: &DicomFile| match &after_element(file, &c.path).unwrap().value {
                    Value::Bytes(bytes) => day_number(&text(bytes)[..8]),
                    other => panic!("{other:?}"),
                };
                (day(before), day(after))
            })
            .collect();
        for (a_old, a_new) in &dates {
            for (b_old, b_new) in &dates {
                assert_eq!(b_new - a_new, b_old - a_old);
            }
        }
    }
    assert_eq!(dir.snapshot(), before_disk, "nothing was written");
}

// @req-7.6 @integration: Pixel Data is byte-identical in every output file,
// the files read in full from disk, and the originals are unchanged.
#[test]
fn pixel_data_is_byte_identical_in_every_copy() {
    let (dir, workspace) = open_patient("pixels");
    let mut full = Vec::new();
    for open in workspace.files() {
        let sigiledit_model::Location::Disk(path) = &open.location else {
            panic!("a disk file");
        };
        let bytes = std::fs::read(path).unwrap();
        full.push(sigiledit_dicom::parse_bytes(&bytes, LoadMode::Full).unwrap());
    }
    let before = full.clone();
    let options = DeidOptions::with(&[DeidOption::RetainLongitudinalModifiedDates]);
    let result = deidentify(&full, &options, -30, &Replacements::new()).unwrap();
    let mut with_pixels = 0;
    for (original, copy) in full.iter().zip(&result.files) {
        assert_eq!(copy.pixel_data, original.pixel_data);
        if let Some(pixels) = original.body.get(PIXEL_DATA) {
            assert_eq!(copy.body.get(PIXEL_DATA), Some(pixels));
            with_pixels += 1;
        }
    }
    assert!(with_pixels > 0);
    assert_eq!(full, before);
    drop(workspace);
    drop(dir);
}

// @req-7.1 @integration: on the HNC_001-shaped patient's RT Structure Set
// of 49 structures, the Basic Profile with Modified Dates and Keep
// structure names keeps every ROI Name, so the views name each structure
// as the original does, not *ROI n*; without Keep structure names, or with
// Clean Descriptors, every ROI Name is emptied, as Table E.1-1 says.
#[test]
fn structure_names_are_kept_on_the_hnc_structure_set() {
    use sigiledit_model::graphics::contours::structure_contours;
    use test_corpus::{HncSpec, hnc_roi_names, hnc_session};

    let spec = HncSpec::QUICK;
    let rtstruct = hnc_session(DEFAULT_SEED, &spec)
        .into_iter()
        .find(|file| file.name.ends_with("rtstruct.dcm"))
        .expect("the RT Structure Set");
    let original = sigiledit_dicom::parse_bytes(&rtstruct.bytes, LoadMode::Full).unwrap();
    let names = |file: &DicomFile| -> Vec<Option<String>> {
        let mut structures = structure_contours(file);
        structures.sort_by_key(|s| s.roi_number.parse::<u32>().unwrap_or(u32::MAX));
        structures.into_iter().map(|s| s.name).collect()
    };
    let expected: Vec<Option<String>> = hnc_roi_names(spec.structures)
        .iter()
        .map(|name| Some((*name).to_owned()))
        .collect();
    assert_eq!(expected.len(), 49);
    assert_eq!(names(&original), expected, "the fixture's own names");

    let mut options = DeidOptions::with(&[DeidOption::RetainLongitudinalModifiedDates]);
    options.keep_structure_names = true;
    let input = std::slice::from_ref(&original);
    let kept = deidentify(input, &options, -30, &Replacements::new()).unwrap();
    assert_eq!(kept.failures().count(), 0);
    assert_eq!(names(&kept.files[0]), expected, "every name kept");
    let roi_name_changes: Vec<&DeidChange> = kept
        .changes
        .iter()
        .filter(|change| change.tag() == 0x3006_0026)
        .collect();
    assert_eq!(roi_name_changes.len(), 49);
    assert!(
        roi_name_changes
            .iter()
            .all(|change| change.action == DeidAction::Kept && change.resolved.rule == Rule::Keep)
    );
    // Other structure text keeps the profile's action: removed.
    for change in kept
        .changes
        .iter()
        .filter(|change| [0x3006_0028, 0x3006_0038].contains(&change.tag()))
    {
        assert_eq!(change.action, DeidAction::Removed, "{:?}", change.path);
    }

    for options in [
        DeidOptions::with(&[DeidOption::RetainLongitudinalModifiedDates]),
        DeidOptions {
            keep_structure_names: true,
            ..DeidOptions::with(&[
                DeidOption::RetainLongitudinalModifiedDates,
                DeidOption::CleanDescriptors,
            ])
        },
    ] {
        let emptied = deidentify(input, &options, -30, &Replacements::new()).unwrap();
        assert!(
            names(&emptied.files[0]).iter().all(Option::is_none),
            "{options:?}: every name emptied"
        );
    }
}
